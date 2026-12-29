// SPDX-License-Identifier: Apache-2.0
//! The personal master and the read-only side of adopting an existing setup.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufWriter, Write};
use std::ops::Range;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use cap_fs_ext::{DirExt as _, MetadataExt as _};
use cap_std::fs::{Dir, Metadata};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_types::rulesync::{
    AdoptionChange, AdoptionNewFiles, AdoptionPlan, AdoptionReadWhenNeeded, AdoptionSkill,
    AdoptionSkillOutcome, AdoptionTextDiff, AdoptionTool, KeptInPlace, RulesSetupCode as Code,
    RulesSetupNotice, RulesSetupTool,
};
use wenlan_types::rulesync_skill::SavedSkillTool;

use crate::rulesync_adopt::{
    self, AdoptedSkill, Adoption, AdoptionEntry, AdoptionLink, AdoptionSkip, AdoptionTarget,
};
use crate::skill_locations::{AGENT_SKILLS_DIR, CURSOR_SKILLS_DIR};

#[path = "rulesync_credentials.rs"]
pub mod credentials;
pub use credentials::reject_secret_lines;

#[path = "rulesync_delivery_worktrees.rs"]
mod delivery_worktrees;
#[path = "rulesync_skill_preview.rs"]
mod skill_preview;
pub use delivery_worktrees::DeliveryWorktrees;

/// Identify a single directory entry. Hard links share a file identity but
/// represent distinct entries.
pub fn directory_entry_identity(metadata: &Metadata) -> Option<(u64, u64)> {
    let inode = metadata.ino();
    (inode != 0 && (metadata.is_dir() || metadata.nlink() == 1)).then(|| (metadata.dev(), inode))
}

/// Return the listed spelling when a lookup opens a differently spelled
/// entry. The volume determines which spellings resolve together.
pub fn case_alias_in(directory: &Dir, name: &OsStr) -> io::Result<Option<OsString>> {
    let path = Path::new(name);
    if path.file_name() != Some(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a directory entry name",
        ));
    }
    let requested = match directory.symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    for entry in directory.entries()? {
        if entry?.file_name() == name {
            return Ok(None);
        }
    }
    // No literal name was listed. Match the entry only when its identity
    // distinguishes it from every hard link, including links in this folder.
    let identity = directory_entry_identity(&requested)
        .ok_or_else(|| io::Error::other("cannot identify an alternate directory spelling"))?;
    for entry in directory.entries()? {
        let other = entry?.file_name();
        if directory_entry_identity(&directory.symlink_metadata(&other)?) == Some(identity) {
            return Ok((other != name).then_some(other));
        }
    }
    Err(io::Error::other(
        "directory entry changed while checking its spelling",
    ))
}

/// The order of the team and project sections a wiki pull request commits
/// to a repository, where no one's own rules are. In a member's checkout
/// their own rules win instead (`rulesync_team_part::TEAM_RULES_LOSE_TO_OWN`).
pub const RULE_PRECEDENCE: &str =
    "Rules are listed from broadest to most specific. When two disagree, follow the later one.";
pub const LEGACY_RULE_PRECEDENCE: &str = "When instructions disagree, project rules come first, followed by team rules and personal rules.";

#[cfg(any(windows, test))]
const WINDOWS_INHERITED_ACE: u8 = 0x10;

#[cfg(any(windows, test))]
fn windows_replacement_problem(
    owner: &[u8],
    assignable_owners: &[Vec<u8>],
    has_security_policy: bool,
) -> Option<&'static str> {
    // An elevated administrator's files are owned by its default owner
    // (BUILTIN\Administrators), not its user SID. Accept any owner the
    // process may assign itself, so the owner it keeps is the one it can set.
    if !assignable_owners.iter().any(|sid| sid == owner) {
        return Some("the Windows owner is not the process user or one of its owner groups");
    }
    windows_policy_problem(has_security_policy)
}

#[cfg(any(windows, test))]
fn windows_policy_problem(has_security_policy: bool) -> Option<&'static str> {
    has_security_policy.then_some("the Windows entry has an integrity label or security policy")
}

#[cfg(any(windows, test))]
fn windows_sacl_problem(protected: bool, ace_flags: &[u8]) -> Option<&'static str> {
    if protected {
        return Some("the Windows system access list is protected");
    }
    ace_flags
        .iter()
        .any(|flags| flags & WINDOWS_INHERITED_ACE == 0)
        .then_some("the Windows system access list contains an explicit entry")
}

#[cfg(any(windows, test))]
struct WindowsDacl<'a> {
    protected: bool,
    revision: Option<u8>,
    aces: Vec<&'a [u8]>,
}

#[cfg(any(windows, test))]
impl WindowsDacl<'_> {
    fn matches(&self, other: &Self) -> bool {
        if self.protected != other.protected || self.revision.is_some() != other.revision.is_some()
        {
            return false;
        }
        if self.protected {
            return self.revision == other.revision && self.aces == other.aces;
        }

        // An unprotected set can re-merge ACEs inherited from the staging
        // folder. Verify the ordered bytes of the explicit ACEs and the
        // protection bit. A null DACL is distinct from an empty DACL.
        let explicit = |ace: &&[u8]| ace[1] & WINDOWS_INHERITED_ACE == 0;
        self.aces
            .iter()
            .copied()
            .filter(explicit)
            .eq(other.aces.iter().copied().filter(explicit))
    }
}

#[cfg(test)]
mod rulesync_windows_descriptor_tests {
    use super::{windows_replacement_problem, windows_sacl_problem, WindowsDacl};

    #[test]
    fn replacement_requires_an_assignable_owner_and_no_security_policy() {
        let owners = [b"user".to_vec(), b"admins".to_vec()];
        assert_eq!(windows_replacement_problem(b"user", &owners, false), None);
        // An elevated process's files are owned by its owner group.
        assert_eq!(windows_replacement_problem(b"admins", &owners, false), None);
        assert_eq!(
            windows_replacement_problem(b"other", &owners, false),
            Some("the Windows owner is not the process user or one of its owner groups"),
        );
        assert_eq!(
            windows_replacement_problem(b"group", &[b"user".to_vec()], false),
            Some("the Windows owner is not the process user or one of its owner groups"),
        );
        assert_eq!(
            windows_replacement_problem(b"user", &owners, true),
            Some("the Windows entry has an integrity label or security policy"),
        );
    }

    #[test]
    fn explicit_auditing_and_protected_sacls_are_refused() {
        assert_eq!(windows_sacl_problem(false, &[]), None);
        assert_eq!(windows_sacl_problem(false, &[0x50, 0x90]), None);
        assert_eq!(
            windows_sacl_problem(true, &[]),
            Some("the Windows system access list is protected"),
        );
        assert_eq!(
            windows_sacl_problem(false, &[0x50, 0x80]),
            Some("the Windows system access list contains an explicit entry"),
        );
    }

    #[test]
    fn readback_preserves_ace_bytes_order_and_protection() {
        let allow = &[0, 0, 8, 0, 1, 0, 0, 0][..];
        let deny = &[1, 0, 8, 0, 1, 0, 0, 0][..];
        let different_deny = &[1, 0, 8, 0, 2, 0, 0, 0][..];
        let inherited = &[0, 0x10, 8, 0, 2, 0, 0, 0][..];
        let remerged = &[0, 0x10, 8, 0, 4, 0, 0, 0][..];
        let read = |protected, aces| WindowsDacl {
            protected,
            revision: Some(2),
            aces,
        };
        let original = read(false, vec![deny, allow, inherited]);
        assert!(original.matches(&read(false, vec![deny, allow, remerged])));
        assert!(!original.matches(&read(false, vec![allow, deny, inherited])));
        assert!(!original.matches(&read(false, vec![deny, inherited])));
        assert!(!original.matches(&read(false, vec![different_deny, allow, inherited])));
        assert!(!original.matches(&read(true, vec![deny, allow, inherited])));
        let protected = read(true, vec![deny, allow, inherited]);
        assert!(protected.matches(&read(true, vec![deny, allow, inherited])));
        assert!(!protected.matches(&read(true, vec![deny, allow, remerged])));
    }

    #[test]
    fn readback_distinguishes_a_null_dacl_from_an_empty_dacl() {
        let null = WindowsDacl {
            protected: false,
            revision: None,
            aces: Vec::new(),
        };
        let empty = WindowsDacl {
            revision: Some(2),
            aces: Vec::new(),
            ..null
        };
        assert!(!null.matches(&empty));
    }
}

#[cfg(windows)]
pub use windows_acl::{
    check_windows_replacement, copy_windows_dacl, keep_windows_dacl, open_windows_tool_dir,
    prepare_windows_file_replacement, read_windows_owner, windows_access_error,
    windows_owner_is_assignable, windows_permissions_error,
};

#[cfg(windows)]
mod windows_acl {
    use super::{
        windows_policy_problem, windows_replacement_problem, windows_sacl_problem, WindowsDacl,
    };
    use cap_fs_ext::DirExt as _;
    use cap_std::fs::Dir;
    use std::{
        ffi::c_void,
        io,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
        path::Path,
        ptr::null_mut,
        slice,
    };

    const SE_FILE_OBJECT: u32 = 1;
    const OWNER_SECURITY_INFORMATION: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 4;
    const SACL_SECURITY_INFORMATION: u32 = 8;
    const LABEL_SECURITY_INFORMATION: u32 = 0x10;
    const ATTRIBUTE_SECURITY_INFORMATION: u32 = 0x20;
    const SCOPE_SECURITY_INFORMATION: u32 = 0x40;
    const PROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x8000_0000;
    const UNPROTECTED_DACL_SECURITY_INFORMATION: u32 = 0x2000_0000;
    const SE_DACL_PROTECTED: u16 = 0x1000;
    const SE_SACL_PROTECTED: u16 = 0x2000;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const WRITE_OWNER: u32 = 0x0008_0000;
    const ACCESS_SYSTEM_SECURITY: u32 = 0x0100_0000;
    const SHARE_READ_WRITE_DELETE: u32 = 0x7;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER: u32 = 1;
    const TOKEN_GROUPS: u32 = 2;
    const TOKEN_OWNER: u32 = 4;
    const SE_GROUP_ENABLED: u32 = 0x4;
    const SE_GROUP_OWNER: u32 = 0x8;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

    #[repr(C)]
    struct AclHeader {
        revision: u8,
        reserved: u8,
        size: u16,
        ace_count: u16,
        reserved2: u16,
    }

    #[repr(C)]
    struct AceHeader {
        kind: u8,
        flags: u8,
        size: u16,
    }

    // TOKEN_USER contains a single SID_AND_ATTRIBUTES.
    #[repr(C)]
    struct SidAndAttributes {
        sid: *mut c_void,
        attributes: u32,
    }

    // TOKEN_GROUPS is a count followed by that many SID_AND_ATTRIBUTES.
    #[repr(C)]
    struct TokenGroups {
        count: u32,
        groups: [SidAndAttributes; 1],
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetSecurityInfo(
            handle: RawHandle,
            object_type: u32,
            security_info: u32,
            owner: *mut *mut c_void,
            group: *mut *mut c_void,
            dacl: *mut *mut AclHeader,
            sacl: *mut *mut AclHeader,
            descriptor: *mut *mut c_void,
        ) -> u32;
        fn SetSecurityInfo(
            handle: RawHandle,
            object_type: u32,
            security_info: u32,
            owner: *mut c_void,
            group: *mut c_void,
            dacl: *mut AclHeader,
            sacl: *mut AclHeader,
        ) -> u32;
        fn GetSecurityDescriptorControl(
            descriptor: *mut c_void,
            control: *mut u16,
            revision: *mut u32,
        ) -> i32;
        fn GetSecurityDescriptorSacl(
            descriptor: *mut c_void,
            present: *mut i32,
            sacl: *mut *mut AclHeader,
            defaulted: *mut i32,
        ) -> i32;
        fn GetAce(acl: *mut AclHeader, index: u32, ace: *mut *mut c_void) -> i32;
        fn GetLengthSid(sid: *mut c_void) -> u32;
        fn OpenProcessToken(process: RawHandle, access: u32, token: *mut RawHandle) -> i32;
        fn GetTokenInformation(
            token: RawHandle,
            class: u32,
            buffer: *mut c_void,
            length: u32,
            needed: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> RawHandle;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn ReOpenFile(handle: RawHandle, access: u32, share: u32, flags: u32) -> RawHandle;
    }

    struct SecurityDescriptor {
        ptr: *mut c_void,
        owner: *mut c_void,
        dacl: *mut AclHeader,
    }

    impl SecurityDescriptor {
        fn read(entry: &impl AsRawHandle, flags: u32) -> io::Result<Self> {
            let mut sd = Self {
                ptr: null_mut(),
                owner: null_mut(),
                dacl: null_mut(),
            };
            let owner = if flags & OWNER_SECURITY_INFORMATION != 0 {
                &mut sd.owner
            } else {
                null_mut()
            };
            let dacl = if flags & DACL_SECURITY_INFORMATION != 0 {
                &mut sd.dacl
            } else {
                null_mut()
            };
            // SAFETY: the handle stays open and the output pointers are writable.
            // The owner and ACL are stored inside the owned descriptor.
            let status = unsafe {
                GetSecurityInfo(
                    entry.as_raw_handle(),
                    SE_FILE_OBJECT,
                    flags,
                    owner,
                    null_mut(),
                    dacl,
                    null_mut(),
                    &mut sd.ptr,
                )
            };
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            if sd.ptr.is_null() || (flags & OWNER_SECURITY_INFORMATION != 0 && sd.owner.is_null()) {
                return Err(io::Error::other(
                    "the Windows security descriptor is unavailable",
                ));
            }
            Ok(sd)
        }

        fn owner(&self) -> &[u8] {
            // SAFETY: the caller requested OWNER_SECURITY_INFORMATION and
            // GetSecurityInfo supplied a SID in the live descriptor.
            unsafe { slice::from_raw_parts(self.owner.cast(), GetLengthSid(self.owner) as usize) }
        }

        fn control(&self) -> io::Result<u16> {
            let mut control = 0;
            let mut revision = 0;
            // SAFETY: the descriptor is live and both outputs are writable.
            if unsafe { GetSecurityDescriptorControl(self.ptr, &mut control, &mut revision) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(control)
        }

        fn sacl(&self) -> io::Result<*mut AclHeader> {
            let mut present = 0;
            let mut list = null_mut();
            let mut defaulted = 0;
            // SAFETY: the descriptor is live and all outputs are writable.
            if unsafe {
                GetSecurityDescriptorSacl(self.ptr, &mut present, &mut list, &mut defaulted)
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(if present != 0 { list } else { null_mut() })
        }

        fn dacl(&self) -> io::Result<WindowsDacl<'_>> {
            let protected = self.control()? & SE_DACL_PROTECTED != 0;
            let mut dacl = WindowsDacl {
                protected,
                revision: None,
                aces: Vec::new(),
            };
            // SAFETY: any returned ACL is owned by this live descriptor.
            if let Some(list) = unsafe { self.dacl.as_ref() } {
                dacl.revision = Some(list.revision);
                for index in 0..u32::from(list.ace_count) {
                    let ace = ace_at(self.dacl, index)?;
                    // SAFETY: GetAce points to an ACE whose header gives the
                    // length within the live descriptor.
                    let bytes = unsafe {
                        slice::from_raw_parts(ace.cast::<u8>(), usize::from((*ace).size))
                    };
                    dacl.aces.push(bytes);
                }
            }
            Ok(dacl)
        }

        fn set_staged_owner(&self, staged: &impl AsRawHandle) -> io::Result<()> {
            if SecurityDescriptor::read(staged, OWNER_SECURITY_INFORMATION)?.owner() == self.owner()
            {
                return Ok(());
            }
            // The process token can have a default owner different from its
            // user SID. ReplaceFileW documents DACL preservation, so ensure
            // the replacement starts with the owner we intend to retain.
            let writable = reopen(staged, READ_CONTROL | WRITE_OWNER)?;
            // SAFETY: writable is live and self owns the owner SID.
            let status = unsafe {
                SetSecurityInfo(
                    writable.as_raw_handle(),
                    SE_FILE_OBJECT,
                    OWNER_SECURITY_INFORMATION,
                    self.owner,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                )
            };
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            Ok(())
        }
    }

    impl Drop for SecurityDescriptor {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: GetSecurityInfo allocates this buffer for LocalFree.
                unsafe { LocalFree(self.ptr) };
            }
        }
    }

    fn ace_at(list: *mut AclHeader, index: u32) -> io::Result<*const AceHeader> {
        let mut ace = null_mut();
        // SAFETY: the caller holds the descriptor with this ACL and bounds
        // index by its ACE count. The output pointer is writable.
        if unsafe { GetAce(list, index, &mut ace) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let ace = ace.cast::<AceHeader>();
        // SAFETY: GetAce returned an entry starting with an ACE_HEADER.
        let header = unsafe { ace.as_ref() }
            .ok_or_else(|| io::Error::other("a Windows access rule is unavailable"))?;
        if usize::from(header.size) < std::mem::size_of::<AceHeader>() {
            return Err(io::Error::other("invalid Windows access rule length"));
        }
        Ok(ace)
    }

    pub fn windows_permissions_error(error: io::Error) -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            format!("left unmanaged: could not preserve Windows permissions ({error})"),
        )
    }

    pub fn windows_access_error(error: io::Error) -> io::Error {
        if error.kind() == io::ErrorKind::PermissionDenied {
            windows_permissions_error(error)
        } else {
            error
        }
    }

    pub fn open_windows_tool_dir(parent: &Dir, name: &Path) -> io::Result<Dir> {
        parent.open_dir_nofollow(name).map_err(windows_access_error)
    }

    /// Whether the process may keep `owner` as the owner of a file it writes.
    pub fn windows_owner_is_assignable(owner: &[u8]) -> io::Result<bool> {
        assignable_owners()
            .map(|owners| owners.iter().any(|sid| sid == owner))
            .map_err(windows_permissions_error)
    }

    fn token_information(
        token: &OwnedHandle,
        class: u32,
        minimum: usize,
    ) -> io::Result<Vec<usize>> {
        let mut length = 0;
        // SAFETY: a null buffer and zero size query the required byte count.
        if unsafe { GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut length) }
            == 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER) {
                return Err(error);
            }
        }
        if (length as usize) < minimum {
            return Err(io::Error::other("the Windows process token is unavailable"));
        }
        let mut buffer = vec![0usize; (length as usize).div_ceil(std::mem::size_of::<usize>())];
        // SAFETY: the buffer is pointer-aligned and has at least length bytes.
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                class,
                buffer.as_mut_ptr().cast(),
                length,
                &mut length,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(buffer)
    }

    fn copy_sid(sid: *mut c_void) -> Vec<u8> {
        // SAFETY: the SID stays valid while its token buffer lives and is copied here.
        unsafe { slice::from_raw_parts(sid.cast(), GetLengthSid(sid) as usize) }.to_vec()
    }

    /// The owners the process may assign: its user, its default owner, and
    /// enabled groups marked as owner groups.
    fn assignable_owners() -> io::Result<Vec<Vec<u8>>> {
        let mut token = null_mut();
        // SAFETY: GetCurrentProcess is a valid pseudo-handle and token is writable.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: OpenProcessToken returned a new owned handle.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let user = token_information(&token, TOKEN_USER, std::mem::size_of::<SidAndAttributes>())?;
        // SAFETY: GetTokenInformation wrote a TOKEN_USER whose SID is in user.
        let mut owners = vec![copy_sid(unsafe {
            (*user.as_ptr().cast::<SidAndAttributes>()).sid
        })];
        let owner = token_information(&token, TOKEN_OWNER, std::mem::size_of::<*mut c_void>())?;
        // SAFETY: GetTokenInformation wrote a TOKEN_OWNER whose SID is in owner.
        owners.push(copy_sid(unsafe { *owner.as_ptr().cast::<*mut c_void>() }));
        let groups = token_information(&token, TOKEN_GROUPS, std::mem::size_of::<u32>())?;
        let list = groups.as_ptr().cast::<TokenGroups>();
        // SAFETY: GetTokenInformation wrote a TOKEN_GROUPS with count entries in groups.
        let count = unsafe { (*list).count } as usize;
        // SAFETY: the entries follow the count inside the same buffer.
        let entries = unsafe {
            slice::from_raw_parts(
                std::ptr::addr_of!((*list).groups).cast::<SidAndAttributes>(),
                count,
            )
        };
        let owner_group = SE_GROUP_ENABLED | SE_GROUP_OWNER;
        owners.extend(
            entries
                .iter()
                .filter(|group| group.attributes & owner_group == owner_group)
                .map(|group| copy_sid(group.sid)),
        );
        Ok(owners)
    }

    fn reopen(entry: &impl AsRawHandle, access: u32) -> io::Result<OwnedHandle> {
        // SAFETY: reopen the same live object without a new pathname lookup.
        let handle = unsafe {
            ReOpenFile(
                entry.as_raw_handle(),
                access,
                SHARE_READ_WRITE_DELETE,
                FILE_FLAG_BACKUP_SEMANTICS,
            )
        };
        if handle as isize == -1 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: ReOpenFile returned a new owned handle.
        Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
    }

    fn check_windows_audit(entry: &impl AsRawHandle) -> io::Result<()> {
        let handle = match reopen(entry, READ_CONTROL | ACCESS_SYSTEM_SECURITY) {
            Ok(handle) => handle,
            // Reading audit entries requires an enabled SeSecurityPrivilege.
            // The ordinary READ_CONTROL checks still apply when it is unavailable.
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_PRIVILEGE_NOT_HELD)
                ) =>
            {
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        let audit = SecurityDescriptor::read(&handle, SACL_SECURITY_INFORMATION)?;
        let protected = audit.control()? & SE_SACL_PROTECTED != 0;
        let sacl = audit.sacl()?;
        let mut flags = Vec::new();
        // SAFETY: any returned SACL is owned by the live descriptor.
        if let Some(list) = unsafe { sacl.as_ref() } {
            for index in 0..u32::from(list.ace_count) {
                // SAFETY: ace_at returned a header from the live descriptor.
                let ace = unsafe { &*ace_at(sacl, index)? };
                // Security-policy ACE types start with SYSTEM_MANDATORY_LABEL_ACE_TYPE.
                if let Some(problem) = windows_policy_problem(ace.kind >= 0x11) {
                    return Err(io::Error::other(problem));
                }
                flags.push(ace.flags);
            }
        }
        if let Some(problem) = windows_sacl_problem(protected, &flags) {
            return Err(io::Error::other(problem));
        }
        Ok(())
    }

    fn replacement_descriptor(
        entry: &impl AsRawHandle,
        extra: u32,
    ) -> io::Result<SecurityDescriptor> {
        // READ_CONTROL lets us inspect security policy entries without
        // requesting access to the audit portion of the SACL.
        let sd = SecurityDescriptor::read(
            entry,
            OWNER_SECURITY_INFORMATION
                | LABEL_SECURITY_INFORMATION
                | ATTRIBUTE_SECURITY_INFORMATION
                | SCOPE_SECURITY_INFORMATION
                | extra,
        )?;
        let policy = sd.sacl()?;
        // SAFETY: any returned SACL is owned by the live descriptor.
        let has_security_policy =
            unsafe { policy.as_ref() }.is_some_and(|list| list.ace_count != 0);
        if let Some(problem) =
            windows_replacement_problem(sd.owner(), &assignable_owners()?, has_security_policy)
        {
            return Err(io::Error::other(problem));
        }
        if let Some(problem) = windows_sacl_problem(sd.control()? & SE_SACL_PROTECTED != 0, &[]) {
            return Err(io::Error::other(problem));
        }
        check_windows_audit(entry)?;
        Ok(sd)
    }

    pub fn read_windows_owner(entry: &impl AsRawHandle) -> io::Result<Vec<u8>> {
        SecurityDescriptor::read(entry, OWNER_SECURITY_INFORMATION)
            .map(|sd| sd.owner().to_vec())
            .map_err(windows_permissions_error)
    }

    pub fn check_windows_replacement(entry: &impl AsRawHandle) -> io::Result<()> {
        replacement_descriptor(entry, 0)
            .map(|_| ())
            .map_err(windows_permissions_error)
    }

    pub fn prepare_windows_file_replacement(
        old: &impl AsRawHandle,
        staged: &impl AsRawHandle,
    ) -> io::Result<()> {
        replacement_descriptor(old, 0)
            .and_then(|sd| sd.set_staged_owner(staged))
            .map_err(windows_permissions_error)
    }

    /// Give `live`, which has just replaced `old`, the permissions `old` had
    /// when the replacement changed them: Windows works out inherited ones
    /// from the folder the new file was staged in, which misses an entry
    /// meant for direct children only.
    pub fn keep_windows_dacl(old: &impl AsRawHandle, live: &impl AsRawHandle) -> io::Result<()> {
        let same = || {
            let old = SecurityDescriptor::read(old, DACL_SECURITY_INFORMATION)?;
            let live = SecurityDescriptor::read(live, DACL_SECURITY_INFORMATION)?;
            let (old, live) = (old.dacl()?, live.dacl()?);
            Ok(old.protected == live.protected && old.aces == live.aces)
        };
        if same().map_err(windows_permissions_error)? {
            return Ok(());
        }
        copy_windows_dacl(old, live)
    }

    pub fn copy_windows_dacl(old: &impl AsRawHandle, staged: &impl AsRawHandle) -> io::Result<()> {
        (|| {
            let original = replacement_descriptor(old, DACL_SECURITY_INFORMATION)?;
            let expected = original.dacl()?;
            let writable = reopen(staged, READ_CONTROL | WRITE_DAC)?;
            original.set_staged_owner(staged)?;
            let protection = if expected.protected {
                PROTECTED_DACL_SECURITY_INFORMATION
            } else {
                UNPROTECTED_DACL_SECURITY_INFORMATION
            };
            // SAFETY: writable is live and the ACL (or null) is owned by original.
            let status = unsafe {
                SetSecurityInfo(
                    writable.as_raw_handle(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | protection,
                    null_mut(),
                    null_mut(),
                    original.dacl,
                    null_mut(),
                )
            };
            if status != 0 {
                return Err(io::Error::from_raw_os_error(status as i32));
            }
            let copied = SecurityDescriptor::read(
                &writable,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            )?;
            if copied.owner() != original.owner() || !expected.matches(&copied.dacl()?) {
                return Err(io::Error::other(
                    "the copied Windows permissions differ on read-back",
                ));
            }
            Ok(())
        })()
        .map_err(windows_permissions_error)
    }
}

/// Preview only existing physical parents. A planned adoption may replace a
/// symlinked skill folder before applying its child entries.
pub fn check_delivery_paths<'a>(
    home: &Path,
    paths: impl IntoIterator<Item = &'a Path>,
) -> Result<()> {
    let root = Dir::open_ambient_dir(home, cap_std::ambient_authority())?;
    for path in paths {
        let mut directory = root.try_clone()?;
        for component in path.parent().into_iter().flat_map(Path::components) {
            let Component::Normal(name) = component else {
                bail!("delivery path must be relative to the tool home");
            };
            directory = match directory.open_dir_nofollow(name) {
                Ok(child) => child,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => {
                    if directory
                        .symlink_metadata(name)
                        .is_ok_and(|meta| meta.is_symlink())
                    {
                        break;
                    }
                    return Err(error).with_context(|| format!("inspect {}", path.display()));
                }
            };
        }
    }
    Ok(())
}

/// The switch lives in the data root. Test builds without `WENLAN_DATA_DIR`
/// use the per-process scratch root, so tests never read the person's real
/// switch.
fn switch_path() -> std::path::PathBuf {
    #[cfg(any(test, feature = "scratch-config"))]
    if crate::env_compat::var_compat("WENLAN_DATA_DIR").is_none() {
        return crate::config::scratch_root().join("rulesync.on");
    }
    crate::config::data_root().join("rulesync.on")
}

/// One switch for every writer to the person's tool folders.
/// What a person sees when personal tool sync is off: what is wrong and the
/// command that turns it on.
pub const SYNC_OFF: &str = "Tool sync is off. Turn it on with `wenlan rules on`.";

pub fn enabled() -> bool {
    match std::env::var_os("WENLAN_RULESYNC") {
        Some(value) => value == "1",
        None => switch_path().is_file(),
    }
}

/// Persist the switch in the data root shared by the CLI and daemon.
pub fn set_enabled(on: bool) -> Result<()> {
    let path = switch_path();
    if on {
        std::fs::create_dir_all(path.parent().context("missing data root")?)?;
        if !path.is_file() {
            std::fs::write(path, b"on\n")?;
        }
    } else if let Err(error) = std::fs::remove_file(path) {
        if error.kind() != std::io::ErrorKind::NotFound {
            return Err(error.into());
        }
    }
    Ok(())
}

/// The CLI and daemon resolve the same root, including the existing dev isolation.
pub fn system_home() -> Result<PathBuf> {
    if let Some(state) = std::env::var_os("WENLAN_DEV_STATE_DIR").filter(|value| !value.is_empty())
    {
        return Ok(PathBuf::from(state).join("ai-tools/home"));
    }
    dirs::home_dir().context("cannot find the home directory")
}

pub const CURSOR_RULE_HEADER: &str =
    "---\ndescription: Your personal rules, kept by Wenlan\nalwaysApply: true\n---\n";

pub fn cursor_rule_body(text: &str) -> Option<&str> {
    text.strip_prefix(CURSOR_RULE_HEADER)
        .or_else(|| text.strip_prefix(&CURSOR_RULE_HEADER.replace('\n', "\r\n")))
}

/// One v43.11.0 global output, with a home-relative delivery path.
#[derive(Clone, Copy)]
pub struct GlobalOutput {
    pub renderer: &'static str,
    pub staged: &'static str,
    pub destination: &'static str,
}

impl GlobalOutput {
    const fn native(renderer: &'static str, path: &'static str) -> Self {
        Self::mapped(renderer, path, path)
    }

    const fn mapped(
        renderer: &'static str,
        staged: &'static str,
        destination: &'static str,
    ) -> Self {
        Self {
            renderer,
            staged,
            destination,
        }
    }
}

/// The one sentence that says tools were left out of a rules change because
/// each has something to review, and that the other tools get the change
/// (UX-SKILL-39). The app, the AI tools and the CLI all say it this way.
pub fn skipped_tools_sentence(names: &[&str]) -> Option<String> {
    let (tools, verb, pronoun) = match names {
        [] => return None,
        [one] => ((*one).to_owned(), "is", "it has"),
        [rest @ .., last] => (
            format!("{} and {last}", rest.join(", ")),
            "are",
            "they have",
        ),
    };
    Some(format!(
        "{tools} {verb} not changed by this: {pronoun} something to review. Your other tools get the change."
    ))
}

pub struct PersonalTarget {
    /// Stable key in the adoption master and delivery manifest.
    pub id: &'static str,
    pub agent: &'static str,
    pub tool: SavedSkillTool,
    pub rules: GlobalOutput,
    pub skills: GlobalOutput,
}

impl PersonalTarget {
    pub fn folder(&self) -> &Path {
        // Cursor rules live below `.cursor/rules`, but Cursor is installed as
        // soon as its top-level configuration folder exists.
        if self.id == "cursor" {
            return Path::new(".cursor");
        }
        Path::new(self.rules.destination)
            .parent()
            .expect("tool folder")
    }

    /// Earlier rulesync releases adopted and delivered Codex skills here.
    /// Keep recognizing those copies while new delivery uses the native root.
    pub fn skill_roots(&self) -> impl Iterator<Item = &'static str> {
        [
            Some(self.skills.destination),
            (self.tool == SavedSkillTool::Codex).then_some(".codex/skills"),
        ]
        .into_iter()
        .flatten()
    }

    fn skipped_note(&self) -> String {
        format!(
            "Skipped {} because ~/{} is absent.",
            self.tool.display_name(),
            plan_path(self.folder())
        )
    }
}

const CLAUDE_TARGET: PersonalTarget = PersonalTarget {
    id: "claudecode",
    agent: "claude-code",
    tool: SavedSkillTool::ClaudeCode,
    rules: GlobalOutput::native("claudecode", ".claude/CLAUDE.md"),
    skills: GlobalOutput::native("claudecode", ".claude/skills"),
};

const CODEX_TARGET: PersonalTarget = PersonalTarget {
    id: "codexcli",
    agent: "codex",
    tool: SavedSkillTool::Codex,
    rules: GlobalOutput::native("codexcli", ".codex/AGENTS.md"),
    skills: GlobalOutput::native("codexcli", AGENT_SKILLS_DIR),
};

pub const PERSONAL_TARGETS: &[PersonalTarget] = &[
    CLAUDE_TARGET,
    CODEX_TARGET,
    PersonalTarget {
        id: "geminicli",
        agent: "gemini-cli",
        tool: SavedSkillTool::GeminiCli,
        rules: GlobalOutput::native("antigravity-ide", ".gemini/GEMINI.md"),
        skills: GlobalOutput::mapped("opencode", ".config/opencode/skills", ".gemini/skills"),
    },
    PersonalTarget {
        id: "antigravity-ide",
        agent: "antigravity",
        tool: SavedSkillTool::Antigravity,
        rules: GlobalOutput::mapped(
            "antigravity-ide",
            ".gemini/GEMINI.md",
            ".gemini/config/GEMINI.md",
        ),
        skills: GlobalOutput::native("antigravity-ide", ".gemini/config/skills"),
    },
    PersonalTarget {
        id: "copilotcli",
        agent: "copilot-cli",
        tool: SavedSkillTool::CopilotCli,
        rules: GlobalOutput::native("copilotcli", ".copilot/copilot-instructions.md"),
        skills: GlobalOutput::native("copilotcli", ".copilot/skills"),
    },
    PersonalTarget {
        id: "cursor",
        agent: "cursor",
        tool: SavedSkillTool::Cursor,
        rules: GlobalOutput::mapped("codexcli", ".codex/AGENTS.md", ".cursor/rules/wenlan.mdc"),
        skills: GlobalOutput::native("cursor", CURSOR_SKILLS_DIR),
    },
    PersonalTarget {
        id: "opencode",
        agent: "opencode",
        tool: SavedSkillTool::OpenCode,
        rules: GlobalOutput::native("opencode", ".config/opencode/AGENTS.md"),
        skills: GlobalOutput::native("opencode", ".config/opencode/skills"),
    },
    PersonalTarget {
        id: "musecode",
        agent: "muse-code",
        tool: SavedSkillTool::MuseCode,
        rules: GlobalOutput::mapped("codexcli", ".codex/AGENTS.md", ".config/muse/AGENTS.md"),
        skills: GlobalOutput::native("musecode", ".config/muse/skills"),
    },
];

pub fn personal_target(id: &str) -> Option<&'static PersonalTarget> {
    PERSONAL_TARGETS.iter().find(|target| target.id == id)
}

pub fn discover_adoption(home: &Path) -> Result<Adoption> {
    let (installed, skipped) = installed_targets(home, PERSONAL_TARGETS.iter())?;
    let tools = installed.iter().map(|target| target.id);
    let files = rulesync_adopt::discover_personal_files(home, tools, &BTreeSet::new())?;
    let mut adoption = discover_targets(home, &installed, None, Some(files))?;
    adoption.settings = crate::rulesync_settings::personal::Adoption::discover(home)?;
    record_skipped_tools(&mut adoption, skipped);
    Ok(adoption)
}

pub fn additional_targets(
    home: &Path,
    master: &PersonalMaster,
) -> Result<Vec<&'static PersonalTarget>> {
    let candidates = PERSONAL_TARGETS.iter().filter(|target| {
        !master.delivers_rules(target.id) && !master.kept_own_rule_files.contains(target.id)
    });
    Ok(installed_targets(home, candidates)?.0)
}

/// A tool that keeps its own version of its rule file takes the shared rules
/// again: only that tool's rule file, read through the same import handling
/// as Bring in. No skills, other tools, personal files or settings.
pub fn discover_kept_rule_file(
    home: &Path,
    master: &PersonalMaster,
    tool: &str,
    imported_rule_paths: &BTreeSet<PathBuf>,
) -> Result<Adoption> {
    let target = personal_target(tool).context("unknown tool")?;
    ensure!(
        master.kept_own_rule_files.contains(target.id),
        "{} doesn't keep its own version of its rule file.",
        target.tool.display_name()
    );
    let targets = [AdoptionTarget {
        tool: target.id.into(),
        rules_path: Some(target.rules.destination.into()),
        skills_path: None,
    }];
    let mut adoption = rulesync_adopt::discover_kept_with_shared(
        home,
        &targets,
        &master.shared,
        imported_rule_paths,
    )?;
    adoption.skills.clear();
    adoption.skipped.clear();
    check_delivery_paths(home, adoption.files.keys().map(PathBuf::as_path))?;
    delivery_worktrees::review_destinations(home, &mut adoption, &targets)?;
    // Only writing that file brings the tool back. When Wenlan can't write it
    // (a linked file, say), refuse and leave the setup as it is.
    let destination = Path::new(target.rules.destination);
    if !adoption.files.contains_key(destination) {
        let reason = adoption
            .skipped_rules
            .get(destination)
            .map_or(String::new(), |skip| format!(" {}", skip.reason));
        bail!(
            "Wenlan can't write {} for {} now, so it still keeps its own version. Nothing was changed.{reason}",
            destination.display(),
            target.tool.display_name()
        );
    }
    Ok(adoption)
}

pub fn discover_additional_adoption(
    home: &Path,
    master: &PersonalMaster,
    shared: &str,
    known_files: &BTreeSet<PathBuf>,
) -> Result<Adoption> {
    discover_additional_adoption_with_reenrollment(
        home,
        master,
        shared,
        known_files,
        &BTreeMap::new(),
        &BTreeSet::new(),
        &BTreeSet::new(),
    )
}

/// Discover additional tools while allowing a saved overlay to replace a
/// differing restored file only when its exact original bytes are recognized.
/// `team_skill_folders` are the skill folders Wenlan placed for a team: they
/// are the team's, never brought in as the person's own.
pub fn discover_additional_adoption_with_reenrollment(
    home: &Path,
    master: &PersonalMaster,
    shared: &str,
    known_files: &BTreeSet<PathBuf>,
    restored_tool_file_fingerprints: &BTreeMap<String, String>,
    imported_rule_paths: &BTreeSet<PathBuf>,
    team_skill_folders: &BTreeSet<PathBuf>,
) -> Result<Adoption> {
    let installed = additional_targets(home, master)?;
    let tools = master
        .overlays
        .keys()
        .map(String::as_str)
        .chain(installed.iter().map(|target| target.id));
    let files = rulesync_adopt::discover_personal_files(home, tools, known_files)?;
    let mut adoption = discover_targets(
        home,
        &installed,
        Some((shared, imported_rule_paths, team_skill_folders)),
        Some(files),
    )?;
    // An overlay saved before enrollment remains the person's authority.
    // A different existing tool file needs explicit reconciliation; it must
    // not be silently replaced by either copy during Bring in.
    for tool in &master.unenrolled_overlays {
        let Some(saved) = master.overlays.get(tool) else {
            bail!("A saved tool rule layer is missing. Leave the setup unchanged and repair it first.");
        };
        let Some(imported) = adoption.overlays.get_mut(tool) else {
            continue;
        };
        let restored_file_matches =
            if let Some(expected) = restored_tool_file_fingerprints.get(tool) {
                let target = personal_target(tool).context("unknown saved tool rule layer")?;
                match adoption
                    .files
                    .get(Path::new(target.rules.destination))
                    .map(|file| &file.before)
                {
                    Some(AdoptionEntry::File(bytes)) => fingerprint(bytes)? == *expected,
                    Some(
                        AdoptionEntry::Missing
                        | AdoptionEntry::Symlink { .. }
                        | AdoptionEntry::Directory,
                    )
                    | None => false,
                }
            } else {
                false
            };
        ensure!(
            saved.is_empty()
                || imported.is_empty()
                || *imported == *saved
                || restored_file_matches,
            "{}: the saved tool rules and existing tool file differ. Reconcile them before Bring in: add the saved rules you want to the file, then remove them from that tool's rules in Wenlan.",
            personal_target(tool).map_or(tool.as_str(), |target| target.tool.display_name())
        );
        if !saved.is_empty() {
            imported.clone_from(saved);
            let target = personal_target(tool).context("unknown saved tool rule layer")?;
            if let Some(file) = adoption.files.get_mut(Path::new(target.rules.destination)) {
                file.after = AdoptionEntry::File(
                    rulesync_adopt::personal_rule_body(
                        shared,
                        saved,
                        tool,
                        adoption.codex_sync_replaced,
                    )
                    .into_bytes(),
                );
            }
        }
    }
    adoption.settings = crate::rulesync_settings::personal::Adoption::discover(home)?;
    adoption.added_tools = installed
        .iter()
        .map(|target| target.tool.display_name().to_owned())
        .collect();
    Ok(adoption)
}

pub fn additional_personal_files(
    home: &Path,
    master: &PersonalMaster,
    known_files: &BTreeSet<PathBuf>,
) -> Result<Vec<PathBuf>> {
    let tools = master.overlays.keys().map(String::as_str);
    Ok(
        rulesync_adopt::discover_personal_files(home, tools, known_files)?
            .files
            .into_keys()
            .collect(),
    )
}

fn installed_targets<'a>(
    home: &Path,
    candidates: impl Iterator<Item = &'a PersonalTarget>,
) -> Result<(Vec<&'a PersonalTarget>, Vec<&'a PersonalTarget>)> {
    let root = Dir::open_ambient_dir(home, cap_std::ambient_authority())?;
    let mut targets = Vec::new();
    let mut skipped_tools = Vec::new();
    for target in candidates {
        match root.symlink_metadata(target.folder()) {
            Ok(_) => targets.push(target),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                skipped_tools.push(target);
            }
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("inspect {}", target.folder().display()));
            }
        }
    }
    Ok((targets, skipped_tools))
}

fn record_skipped_tools(adoption: &mut Adoption, tools: Vec<&PersonalTarget>) {
    for target in tools {
        adoption.skipped_tools.push(target.skipped_note());
        adoption.skipped_tool_codes.push(RulesSetupNotice::for_tool(
            Code::ToolMissing,
            target.tool.display_name(),
        ));
    }
}

/// The catalog name for a home-relative adoption destination.
pub fn adoption_tool(path: &Path) -> Option<RulesSetupTool> {
    let personal_file = crate::rulesync_personal_files::LOCATIONS
        .iter()
        .find(|spec| path.starts_with(spec.directory));
    PERSONAL_TARGETS
        .iter()
        .find(|target| {
            path == Path::new(target.rules.destination)
                || target.skill_roots().any(|root| path.starts_with(root))
                || personal_file.is_some_and(|file| file.tool == target.id)
                || (target.id == "antigravity-ide"
                    && (path.starts_with(".gemini/config/workflows")
                        || path.starts_with(".gemini/antigravity/global_workflows")))
        })
        .map(|target| RulesSetupTool {
            id: target.agent.into(),
            name: target.tool.display_name().into(),
        })
}

/// The unit a preview counts for a new file: the skill folder for a file
/// inside a skills directory, otherwise the file itself.
fn new_file_unit(path: &Path) -> PathBuf {
    PERSONAL_TARGETS
        .iter()
        .flat_map(PersonalTarget::skill_roots)
        .find_map(|root| {
            let rest = path.strip_prefix(root).ok()?;
            let folder = rest.components().next()?;
            Some(Path::new(root).join(folder))
        })
        .unwrap_or_else(|| path.to_path_buf())
}

fn discover_targets(
    home: &Path,
    installed: &[&PersonalTarget],
    saved_rules: Option<(&str, &BTreeSet<PathBuf>, &BTreeSet<PathBuf>)>,
    personal_files: Option<rulesync_adopt::PersonalFileDiscovery>,
) -> Result<Adoption> {
    let targets: Vec<_> = installed
        .iter()
        .flat_map(|target| {
            target
                .skill_roots()
                .enumerate()
                .map(|(index, root)| AdoptionTarget {
                    tool: target.id.into(),
                    rules_path: (index == 0).then(|| target.rules.destination.into()),
                    skills_path: Some(root.into()),
                })
        })
        .collect();
    let mut adoption = if let Some((shared, imported_rule_paths, not_the_persons)) = saved_rules {
        rulesync_adopt::discover_with_shared(
            home,
            &targets,
            shared,
            imported_rule_paths,
            not_the_persons,
        )?
    } else {
        rulesync_adopt::discover(home, &targets)?
    };
    if saved_rules.is_some() {
        adoption.skills.retain(|skill| !skill.locations.is_empty());
        adoption
            .skipped
            .retain(|_, skip| skip.code != Code::SharedSkill);
    }
    if let Some(files) = personal_files {
        files.add_to(&mut adoption)?;
    }
    plan_pointed_files(home, &mut adoption);
    check_delivery_paths(home, adoption.files.keys().map(PathBuf::as_path))?;
    delivery_worktrees::review_destinations(home, &mut adoption, &targets)?;
    Ok(adoption)
}

/// Pointed files brought in as read-when-needed items: each enrolled tool's
/// rule file gets the generated pointers, and each item its own file, all in
/// the one adoption plan the person approves.
fn plan_pointed_files(home: &Path, adoption: &mut Adoption) {
    if adoption.read_when_needed.is_empty() {
        return;
    }
    for target in PERSONAL_TARGETS {
        let Some(overlay) = adoption.overlays.get(target.id) else {
            continue;
        };
        let Some(file) = adoption.files.get_mut(Path::new(target.rules.destination)) else {
            continue;
        };
        let authored = rulesync_adopt::personal_rule_body(
            &adoption.shared,
            overlay,
            target.id,
            adoption.codex_sync_replaced,
        );
        let text =
            with_read_when_needed_pointers(authored, &adoption.read_when_needed, target.id, home);
        file.after = if matches!(file.before, AdoptionEntry::Missing) && text.trim().is_empty() {
            AdoptionEntry::Missing
        } else {
            AdoptionEntry::File(text.into_bytes())
        };
    }
    for (name, item) in &adoption.read_when_needed {
        adoption.files.insert(
            read_when_needed_path(name),
            rulesync_adopt::AdoptionFile {
                before: AdoptionEntry::Missing,
                after: AdoptionEntry::File(read_when_needed_file(&item.body).into_bytes()),
            },
        );
    }
}

fn legacy_skill_previews(adoption: &mut Adoption) {
    for skill in &mut adoption.skills {
        let entry = Path::new("SKILL.md");
        skill.locations.retain(|target, folders| {
            match skill_preview::preview(target, &skill.files[entry]) {
                Ok(rendered) => {
                    for folder in folders.iter() {
                        if let Some(file) = adoption.files.get_mut(&folder.join(entry)) {
                            file.after = AdoptionEntry::File(rendered.clone());
                        }
                    }
                    true
                }
                Err(error) => {
                    for folder in folders.iter() {
                        adoption.files.retain(|path, _| !path.starts_with(folder));
                        adoption.links.remove(folder);
                        adoption.skill_locations.remove(folder);
                        adoption.skipped.insert(
                            folder.clone(),
                            AdoptionSkip::new(
                                Code::SkillPreviewFailed,
                                format!("cannot preview the delivered SKILL.md ({error:#})"),
                            ),
                        );
                    }
                    false
                }
            }
        });
        skill
            .targets
            .retain(|target| skill.locations.contains_key(target));
    }
}

/// Convert the installed metadata to rulesync's source representation when
/// staging an adopted skill for this tool. The master retains the original.
pub fn stage_adopted_skill(target: &str, skill_md: &[u8]) -> Result<Vec<u8>> {
    skill_preview::stage(target, skill_md)
}

pub fn check_skill_frontmatter(source: &[u8], rendered: &[u8]) -> Result<()> {
    skill_preview::check_frontmatter(source, rendered)
}

pub fn fingerprint(value: &impl Serialize) -> Result<String> {
    let mut hash = Sha256::new();
    {
        let mut buffered = BufWriter::new(&mut hash);
        serde_json::to_writer(&mut buffered, value)?;
        buffered.flush()?;
    }
    Ok(format!("{:x}", hash.finalize()))
}

const ADOPTION_TOKEN_VERSION: &str = "adopt-7";
const ADOPTION_FIELDS: [&str; 8] = [
    "file entries",
    "skill locations and upstreams",
    "skipped paths",
    "personal rules",
    "personal skill master",
    "personal commands and subagents",
    "Git worktree destinations",
    "personal settings",
];

fn adoption_digests(adoption: &Adoption) -> Result<[String; ADOPTION_FIELDS.len()]> {
    #[derive(Serialize)]
    enum ApprovedEntry<'a> {
        Entry(&'a AdoptionEntry),
        Link(&'a AdoptionLink),
    }

    let files = adoption
        .files
        .iter()
        .map(|(path, file)| {
            let before = adoption
                .links
                .get(path)
                .map_or(ApprovedEntry::Entry(&file.before), ApprovedEntry::Link);
            (path, (before, &file.after))
        })
        .collect::<BTreeMap<_, _>>();
    // Bind approval to the file operations and the master they create.
    // Link spelling is saved from the live entry at apply time for restore.
    // A worktree's friendly Git name is display-only. Its actual location
    // matters because adoption authorizes future writes there.
    Ok([
        fingerprint(&files)?,
        fingerprint(&(&adoption.skill_locations, &adoption.skill_byte_copies))?,
        fingerprint(&(
            &adoption.skipped,
            &adoption.skipped_rules,
            &adoption.skipped_pointers,
            &adoption.skipped_tools,
            &adoption.added_tools,
            &adoption.credentials,
        ))?,
        fingerprint(&(
            &adoption.shared,
            &adoption.overlays,
            &adoption.imported_rule_paths,
            adoption.codex_sync_replaced,
            &adoption.read_when_needed,
        ))?,
        fingerprint(&adoption.skills)?,
        fingerprint(&(
            adoption.includes_personal_files,
            &adoption.personal_files,
            &adoption.personal_file_notes,
            &adoption.skipped_personal_files,
        ))?,
        fingerprint(&adoption.worktree_writes)?,
        fingerprint(&adoption.settings)?,
    ])
}

pub fn adoption_plan_id(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))[..12].to_owned()
}

pub fn adoption_token(adoption: &Adoption) -> Result<String> {
    Ok(format!(
        "{ADOPTION_TOKEN_VERSION}:{}",
        adoption_digests(adoption)?.join(":")
    ))
}

pub fn verify_adoption_token(adoption: &Adoption, token: &str) -> Result<()> {
    let mut parts = token.split(':');
    ensure!(
        parts.next() == Some(ADOPTION_TOKEN_VERSION)
            && parts.clone().count() == ADOPTION_FIELDS.len(),
        "Unsupported adoption approval token. Review the plan with the current Wenlan CLI."
    );
    for ((field, actual), expected) in ADOPTION_FIELDS
        .into_iter()
        .zip(adoption_digests(adoption)?)
        .zip(parts)
    {
        ensure!(
            actual == expected,
            "The adoption plan changed in {field}. No tool files were written. Review it again."
        );
    }
    Ok(())
}

/// No staging, renderer, daemon, database, or data-root lookup on this path.
pub fn plan_adoption(home: &Path) -> Result<AdoptionPlan> {
    adoption_plan(&discover_adoption(home)?)
}

/// The standalone read-only plan also works before the opt-in writer is enabled.
pub fn plan_adoption_offline(home: &Path) -> Result<AdoptionPlan> {
    if enabled() {
        let mut plan = plan_adoption(home)?;
        plan.token.clear();
        plan.plan_id.clear();
        plan.note_codes.insert(0, Code::OfflineInventory.into());
        plan.notes.insert(0, "Offline inventory from the installed files. Run `wenlan rules adopt` with the local daemon to see the exact deliveries and additions to your setup.".into());
        Ok(plan)
    } else {
        let (installed, skipped) =
            installed_targets(home, [&CLAUDE_TARGET, &CODEX_TARGET].into_iter())?;
        let mut adoption = discover_targets(home, &installed, None, None)?;
        record_skipped_tools(&mut adoption, skipped);
        legacy_skill_previews(&mut adoption);
        let mut plan = adoption_plan(&adoption)?;
        plan.plan_id.clear();
        Ok(plan)
    }
}

/// The home-relative path a person reads in the plan, with `/` between parts on
/// every platform so the same plan reads the same on Windows.
fn plan_path(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn display_entry(entry: &AdoptionEntry) -> (Option<Code>, &str) {
    match entry {
        AdoptionEntry::File(bytes) => match std::str::from_utf8(bytes) {
            Ok(text) if !text.contains('\0') => (None, text),
            _ => (Some(Code::EntryBinary), ""),
        },
        AdoptionEntry::Symlink { bytes, .. } => (
            Some(Code::EntryLink),
            bytes
                .as_deref()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .filter(|text| !text.contains('\0'))
                .unwrap_or_default(),
        ),
        AdoptionEntry::Directory => (Some(Code::EntryDirectory), ""),
        AdoptionEntry::Missing => (None, ""),
    }
}

pub fn adoption_plan(adoption: &Adoption) -> Result<AdoptionPlan> {
    let mut files = Vec::new();
    for (path, file) in &adoption.files {
        if matches!(file.before, AdoptionEntry::Missing)
            && matches!(file.after, AdoptionEntry::Missing)
        {
            continue;
        }
        let personal_source = adoption.personal_files.contains_key(path);
        let personal_note = adoption.personal_file_notes.get(path);
        let tool = adoption_tool(path);
        let mut notice_codes = adoption
            .personal_file_codes
            .get(path)
            .copied()
            .into_iter()
            .collect::<Vec<_>>();
        let path = plan_path(path);
        let entry_text = |entry: &AdoptionEntry| match entry {
            AdoptionEntry::File(bytes) => match std::str::from_utf8(bytes) {
                Ok(text) if !text.contains('\0') => text.to_owned(),
                _ => format!(
                    "{} binary bytes, SHA-256 {:x}\n",
                    bytes.len(),
                    Sha256::digest(bytes)
                ),
            },
            AdoptionEntry::Symlink { target, bytes } => {
                let body = bytes.as_deref().map(String::from_utf8_lossy);
                format!(
                    "symlink -> {}\n{}",
                    target.display(),
                    body.as_deref().unwrap_or("")
                )
            }
            AdoptionEntry::Directory => String::from("directory\n"),
            AdoptionEntry::Missing => String::new(),
        };
        let before = entry_text(&file.before);
        let after = entry_text(&file.after);
        line_changes(&before, &after).with_context(|| format!("cannot fully preview {path}"))?;
        let (added, removed, mut diff) = describe_change(&path, &before, &after);
        // The terminal diff also describes links, directories and binary
        // entries in English. Preview only the underlying text in the app.
        let (before_code, before_text) = display_entry(&file.before);
        let (after_code, after_text) = display_entry(&file.after);
        let text_diff = if before_code.is_some() || after_code.is_some() {
            notice_codes.extend(before_code);
            if after_code != before_code {
                notice_codes.extend(after_code);
            }
            AdoptionTextDiff::Extracted {
                diff: describe_change(&path, before_text, after_text).2,
            }
        } else {
            AdoptionTextDiff::FileText
        };
        if let Some(note) = personal_note {
            diff.push_str(note);
            diff.push('\n');
        } else if personal_source && diff.is_empty() {
            notice_codes.push(Code::PersonalImport);
            diff.push_str("Import the file as a personal source at this path.\n");
        }
        files.push(AdoptionChange {
            path,
            added,
            removed,
            diff,
            tool,
            notice_codes,
            text_diff: Some(text_diff),
        });
    }
    let skipped_tool = |path: &Path, code| {
        if code == Code::SharedSkill {
            None
        } else {
            adoption_tool(path)
        }
    };
    let mut skipped_files = Vec::new();
    for (path, reason) in adoption
        .skipped
        .iter()
        .chain(&adoption.skipped_rules)
        .chain(&adoption.skipped_personal_files)
    {
        let diff = if adoption.skipped_personal_files.contains_key(path) {
            format!("Skipped and left unmanaged: {}.\n", reason.reason)
        } else {
            format!(
                "Skipped ({}). Stays where it is, not managed.\n",
                reason.reason
            )
        };
        skipped_files.push(plan_path(path));
        files.push(AdoptionChange {
            path: plan_path(path),
            added: 0,
            removed: 0,
            diff,
            tool: skipped_tool(path, reason.code),
            notice_codes: vec![reason.code],
            text_diff: None,
        });
    }
    for (path, reason) in &adoption.skipped_pointers {
        skipped_files.push(plan_path(path));
        files.push(AdoptionChange {
            path: plan_path(path),
            added: 0,
            removed: 0,
            diff: format!("Not brought in: {}.\n", reason.reason),
            tool: adoption_tool(path),
            notice_codes: vec![reason.code],
            text_diff: None,
        });
    }
    files.extend(adoption.settings.preview()?);
    let mut skills = adoption
        .skill_locations
        .iter()
        .map(|(path, upstream)| AdoptionSkill {
            path: plan_path(path),
            outcome: upstream
                .clone()
                .map_or(AdoptionSkillOutcome::PlainCopy, |upstream| {
                    AdoptionSkillOutcome::TrackedUpstream { upstream }
                }),
            tool: adoption_tool(path),
            reason_code: None,
            byte_copy_reason: adoption.skill_byte_copies.get(path).cloned(),
            byte_copy_reason_code: adoption
                .skill_byte_copies
                .contains_key(path)
                .then_some(Code::SkillByteCopy),
        })
        .chain(adoption.skipped.iter().map(|(path, reason)| AdoptionSkill {
            path: plan_path(path),
            outcome: AdoptionSkillOutcome::Skipped {
                reason: reason.reason.clone(),
            },
            tool: skipped_tool(path, reason.code),
            reason_code: Some(reason.code),
            byte_copy_reason: None,
            byte_copy_reason_code: None,
        }))
        .collect::<Vec<_>>();
    skills.sort_by(|first, second| first.path.cmp(&second.path));
    let mut notes = Vec::new();
    let mut note_codes = Vec::new();
    if !adoption.added_tools.is_empty() {
        note_codes.push(RulesSetupNotice {
            code: Code::AddTools,
            tools: adoption.added_tools.clone(),
            path: None,
        });
        notes.push(format!(
            "Add to the existing setup: {}.",
            adoption.added_tools.join(", ")
        ));
    }
    if adoption.codex_sync_replaced {
        note_codes.push(Code::CodexScript.into());
        notes.push("Wenlan will update the generated header in the Codex rule file.".into());
    }
    notes.extend(adoption.skipped_tools.iter().cloned());
    note_codes.extend(adoption.skipped_tool_codes.iter().cloned());
    notes.extend(adoption.worktree_notes.iter().cloned());
    note_codes.extend(adoption.worktree_note_codes.iter().cloned());
    if adoption.includes_personal_files {
        note_codes.extend([
            Code::PersonalImportNotes.into(),
            Code::IgnoreUnsupported.into(),
        ]);
        notes.push("Commands and subagents are adopted at their native tool paths. All-tools review shares compatible files with enrolled tools. Tool-specific metadata and Codex TOML subagents stay with their own tool.".into());
        notes.push("Personal ignore: none supported by the eight tools in this setup.".into());
    }
    // Settings notes carry no notice code; keep them after the coded notes so
    // `note_codes` stays aligned with `notes` by index.
    notes.extend(adoption.settings.notes.iter().cloned());
    let token = adoption_token(adoption)?;
    // A new skill copy counts once per folder, not once per file inside it.
    let mut created = BTreeMap::<String, BTreeSet<PathBuf>>::new();
    for (path, file) in &adoption.files {
        if matches!(file.before, AdoptionEntry::Missing)
            && !matches!(file.after, AdoptionEntry::Missing)
        {
            if let Some(tool) = adoption_tool(path) {
                created
                    .entry(tool.name)
                    .or_default()
                    .insert(new_file_unit(path));
            }
        }
    }
    Ok(AdoptionPlan {
        rule_lines: Some(
            std::iter::once(&adoption.shared)
                .chain(adoption.overlays.values())
                .flat_map(|text| text.lines())
                .filter(|line| !line.trim().is_empty())
                .count(),
        ),
        new_files: created
            .into_iter()
            .map(|(tool, units)| AdoptionNewFiles {
                tool,
                files: units.len(),
            })
            .collect(),
        settings: None,
        plan_id: adoption_plan_id(&token),
        token,
        files,
        read_when_needed: adoption
            .read_when_needed
            .iter()
            .map(|(name, item)| AdoptionReadWhenNeeded {
                name: name.clone(),
                when: item.when.clone(),
                text: item.body.clone(),
                path: plan_path(&read_when_needed_path(name)),
            })
            .collect(),
        rule_sources: adoption
            .imported_rule_paths
            .iter()
            .map(|path| format!("~/{}", plan_path(path)))
            .collect(),
        skills,
        notes,
        kept_in_place: adoption
            .settings
            .kept_in_place
            .iter()
            .map(|(tool, count)| KeptInPlace {
                tool: tool.clone(),
                count: *count,
            })
            .collect(),
        note_codes,
        skipped_files,
        skipped_tools: adoption.skipped_tools.clone(),
        skipped_tool_codes: adoption.skipped_tool_codes.clone(),
        tools: PERSONAL_TARGETS
            .iter()
            .filter_map(|target| {
                let rules = usize::from(
                    adoption
                        .files
                        .get(Path::new(target.rules.destination))
                        .is_some_and(|file| !matches!(file.after, AdoptionEntry::Missing)),
                );
                let skills = adoption
                    .skill_locations
                    .keys()
                    .filter(|path| target.skill_roots().any(|root| path.starts_with(root)))
                    .count();
                let other_files = adoption
                    .personal_files
                    .keys()
                    .filter(|path| {
                        crate::rulesync_personal_files::location_of(path)
                            .is_some_and(|location| location.tool == target.id)
                    })
                    .count();
                (adoption.overlays.contains_key(target.id) || rules + skills + other_files > 0)
                    .then(|| AdoptionTool {
                        name: target.tool.display_name().into(),
                        rule_files: rules,
                        skills,
                        other_files,
                    })
            })
            .collect(),
    })
}

/// Wenlan keeps imported text as authored. Only Wenlan-generated additions
/// have already passed through the UX-SKILL-8 escaping in skill_grow.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
pub struct PersonalMaster<Content = Vec<u8>> {
    pub shared: String,
    #[serde(deserialize_with = "deserialize_overlays")]
    pub overlays: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub read_when_needed: BTreeMap<String, ReadWhenNeeded>,
    /// Saved tool rules can exist before a tool is brought in, or after its
    /// setup is restored. They are not evidence that the tool is enrolled.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub unenrolled_overlays: BTreeSet<String>,
    /// Tools that keep their own version of their rule file: one that drops
    /// or changes a shared rule. Wenlan doesn't write that file; shared
    /// changes reach every other tool. Only the person takes it back, with
    /// "use the shared rules again" for that one tool; a full Bring in skips it.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub kept_own_rule_files: BTreeSet<String>,
    /// None denotes a setup saved before Claude import provenance was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claude_imported_rules: Option<BTreeSet<String>>,
    pub codex_sync_replaced: bool,
    pub skills: Vec<AdoptedSkill<Content>>,
    pub overrides: BTreeMap<String, LocalText>,
}

fn deserialize_overlays<'de, D>(
    deserializer: D,
) -> std::result::Result<BTreeMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut overlays = BTreeMap::<String, String>::deserialize(deserializer)?;
    for text in overlays.values_mut() {
        if let Some((body, _)) = rulesync_adopt::generated_header(text) {
            *text = body.trim_start_matches(['\r', '\n']).to_owned();
        }
    }
    Ok(overlays)
}

/// The text without lines that are only an old generator's header comment.
fn without_generated_header_lines(text: &str) -> String {
    text.split_inclusive('\n')
        .filter(|line| {
            !rulesync_adopt::generated_header(line).is_some_and(|(rest, _)| rest.trim().is_empty())
        })
        .collect()
}

/// A personal rule whose full text is delivered to one file and named from
/// each tool's always-loaded rule file by a one-line pointer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadWhenNeeded {
    pub when: String,
    pub body: String,
    /// Personal tool ids this rule is only for; empty means every tool.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub only: BTreeSet<String>,
}

const READ_WHEN_NEEDED_NAME_MAX: usize = 64;
const READ_WHEN_NEEDED_WHEN_MAX: usize = 200;
pub const READ_WHEN_NEEDED_BODY_MAX: usize = 64 * 1024;
const READ_WHEN_NEEDED_HEADER: &str = "<!-- managed by Wenlan: edit on the Rules page -->";

/// A name becomes a file name, so it follows the staged-rule slug rule, in
/// lower case so two names can never share a file on a case-insensitive disk.
pub fn check_read_when_needed_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= READ_WHEN_NEEDED_NAME_MAX
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'),
        "A read-when-needed rule name uses only lowercase letters, digits and dashes, up to {READ_WHEN_NEEDED_NAME_MAX} characters."
    );
    Ok(())
}

/// Where the rule's text is delivered, relative to the home folder.
pub fn read_when_needed_path(name: &str) -> PathBuf {
    Path::new(".wenlan")
        .join("rules")
        .join(format!("{name}.md"))
}

/// The delivered file: a managed marker, a blank line, then the rule text.
pub fn read_when_needed_file(body: &str) -> String {
    format!("{READ_WHEN_NEEDED_HEADER}\n\n{body}")
}

/// The rule text of a delivered file, as edited by hand: the managed marker
/// is optional, and the text keeps the stored shape (one trailing newline).
pub fn read_when_needed_body_from_file(file: &str) -> Result<String> {
    let file = file.replace("\r\n", "\n");
    let body = file.strip_prefix(READ_WHEN_NEEDED_HEADER).unwrap_or(&file);
    let body = body.trim_start_matches('\n').trim_end();
    ensure!(!body.is_empty(), "The edited file has no rule text.");
    let body = format!("{body}\n");
    ensure!(
        body.len() <= READ_WHEN_NEEDED_BODY_MAX,
        "The rule text is longer than 64 KiB."
    );
    Ok(body)
}

fn read_when_needed_pointers(
    items: &BTreeMap<String, ReadWhenNeeded>,
    target: &str,
    home: &Path,
) -> Vec<String> {
    items
        .iter()
        .filter(|(_, item)| item.applies_to(target))
        .map(|(name, item)| {
            read_when_needed_pointer(&item.when, &home.join(read_when_needed_path(name)))
        })
        .collect()
}

/// Authored text, then the "Read when needed" section of this tool's pointers.
fn with_read_when_needed_pointers(
    authored: String,
    items: &BTreeMap<String, ReadWhenNeeded>,
    target: &str,
    home: &Path,
) -> String {
    let pointers = read_when_needed_pointers(items, target, home);
    if pointers.is_empty() {
        return authored;
    }
    let mut addition = String::from("\n## Read when needed\n\n");
    for line in pointers {
        addition.push_str(&line);
        addition.push('\n');
    }
    join_text(&authored, &addition)
}

/// One pointer line: trigger first, then the absolute path as written.
/// A "when" written as a sentence loses its end mark, so the line never
/// reads "Before X., read".
pub fn read_when_needed_pointer(when: &str, path: &Path) -> String {
    let when = when
        .trim_end()
        .trim_end_matches(['.', ',', ';', ':', '。', '，', '；', '：'])
        .trim_end();
    format!("- {when}, read {}", path.display())
}

/// The Bring in preview names each brought-in rule's file from home, as
/// `~/.wenlan/rules/<name>.md`, in the pointer lines Wenlan writes: in the
/// diff and in the text diff the app shows for a linked rule file. The tool
/// file keeps the absolute path; only lines ending in that exact pointer change.
pub fn shorten_read_when_needed_pointers(plan: &mut AdoptionPlan, home: &Path) {
    let names: Vec<String> = plan
        .read_when_needed
        .iter()
        .map(|item| item.name.clone())
        .collect();
    shorten_pointers_named(plan, home, &names);
}

/// The same for a plan that brings in no item but writes pointers to items
/// already saved: "use the shared rules again" in one tool.
pub fn shorten_pointers_named(plan: &mut AdoptionPlan, home: &Path, names: &[String]) {
    for name in names {
        let full = format!(
            ", read {}",
            home.join(read_when_needed_path(name)).display()
        );
        let short = format!(", read ~/.wenlan/rules/{name}.md");
        let shorten = |diff: &mut String| {
            *diff = diff
                .split_inclusive('\n')
                .map(|line| {
                    let (text, end) = line
                        .strip_suffix('\n')
                        .map_or((line, ""), |text| (text, "\n"));
                    text.strip_suffix(&full)
                        .map_or_else(|| line.to_owned(), |start| format!("{start}{short}{end}"))
                })
                .collect();
        };
        for file in &mut plan.files {
            shorten(&mut file.diff);
            if let Some(AdoptionTextDiff::Extracted { diff }) = &mut file.text_diff {
                shorten(diff);
            }
        }
    }
}

impl ReadWhenNeeded {
    pub fn applies_to(&self, target: &str) -> bool {
        self.only.is_empty() || self.only.contains(target)
    }

    /// `When:` line, optional `Only:` line, a blank line, then the body.
    pub fn document(&self) -> String {
        let mut text = format!("When: {}\n", self.when);
        if !self.only.is_empty() {
            let only: Vec<_> = self.only.iter().map(String::as_str).collect();
            text.push_str(&format!("Only: {}\n", only.join(", ")));
        }
        text.push('\n');
        text.push_str(&self.body);
        text
    }

    pub fn parse_document(text: &str) -> Result<Self> {
        let text = text.replace("\r\n", "\n");
        let (first, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
        let when = first
            .strip_prefix("When:")
            .context("Start the rule with a `When:` line saying when to read it.")?
            .trim();
        ensure!(
            !when.is_empty()
                && when.chars().count() <= READ_WHEN_NEEDED_WHEN_MAX
                && !when.chars().any(char::is_control),
            "The `When:` sentence is one line of at most {READ_WHEN_NEEDED_WHEN_MAX} characters."
        );
        let mut only = BTreeSet::new();
        let mut body = rest;
        if let Some(line) = rest.lines().next().and_then(|l| l.strip_prefix("Only:")) {
            for tool in line.split(',').map(str::trim) {
                ensure!(
                    personal_target(tool).is_some(),
                    "Unknown AI tool `{tool}` on the `Only:` line."
                );
                only.insert(tool.to_owned());
            }
            body = rest.split_once('\n').map_or("", |(_, tail)| tail);
        }
        let body = body.trim_start_matches('\n').trim_end();
        ensure!(
            !body.is_empty(),
            "The rule has no text after the `When:` line."
        );
        let body = format!("{body}\n");
        ensure!(
            body.len() <= READ_WHEN_NEEDED_BODY_MAX,
            "The rule text is longer than 64 KiB."
        );
        Ok(Self {
            when: when.to_owned(),
            body,
            only,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalText {
    pub base: String,
    pub edited: String,
}

impl PersonalMaster {
    pub fn enrolls_target(&self, target: &str) -> bool {
        (self.overlays.contains_key(target) && !self.unenrolled_overlays.contains(target))
            || self.kept_own_rule_files.contains(target)
            || self
                .skills
                .iter()
                .any(|skill| skill.targets.contains(target))
    }

    /// Whether Wenlan writes this tool's rule file. A tool that keeps its own
    /// version stays enrolled for its skills but gets no rule changes.
    pub fn delivers_rules(&self, target: &str) -> bool {
        self.enrolls_target(target) && !self.kept_own_rule_files.contains(target)
    }

    pub fn new(adoption: &Adoption) -> Self {
        Self {
            shared: adoption.shared.clone(),
            overlays: adoption.overlays.clone(),
            read_when_needed: adoption.read_when_needed.clone(),
            unenrolled_overlays: BTreeSet::new(),
            kept_own_rule_files: BTreeSet::new(),
            claude_imported_rules: adoption.claude_imported_rules.clone(),
            codex_sync_replaced: adoption.codex_sync_replaced,
            skills: adoption.skills.clone(),
            overrides: BTreeMap::new(),
        }
    }

    /// Only what the person wrote: shared rules plus this tool's own lines.
    pub fn authored_rule_text(&self, target: &str) -> String {
        let overlay = self.overlays.get(target).map(String::as_str).unwrap_or("");
        rulesync_adopt::personal_rule_body(&self.shared, overlay, target, self.codex_sync_replaced)
    }

    /// The pointer lines this tool gets, in name order.
    pub fn read_when_needed_pointers(&self, target: &str, home: &Path) -> Vec<String> {
        read_when_needed_pointers(&self.read_when_needed, target, home)
    }

    /// Authored text, then the generated sections: pointers, then the page
    /// rules under "My rules" (UX-SKILL-31; the older "How I work" heading is
    /// only ever read, never written), the pointer to remembered facts (UX-MEM-8) and the team part.
    pub fn base_rule_text(&self, target: &str, generated: &[String], home: &Path) -> String {
        self.with_generated(target, &self.authored_rule_text(target), generated, home)
    }

    /// `authored` followed by the generated sections this tool gets, as
    /// [`Self::base_rule_text`] adds them. A preview of one tool's rule file
    /// shows it this way, so it equals the file after the next sync.
    pub fn with_generated(
        &self,
        target: &str,
        authored: &str,
        generated: &[String],
        home: &Path,
    ) -> String {
        let generated_all = generated;
        let generated = crate::skill_grow::generated_rule_lines(generated);
        let mut base = with_read_when_needed_pointers(
            authored.to_owned(),
            &self.read_when_needed,
            target,
            home,
        );
        if !generated.is_empty() {
            let mut addition = format!("\n## {}\n\n", crate::skill_grow::TOOL_RULES_HEADING);
            for line in &generated {
                addition.push_str("- ");
                addition.push_str(line);
                addition.push('\n');
            }
            base = join_text(&base, &addition);
        }
        // Where remembered facts are (UX-MEM-8): one line, no fact.
        if let Some(pointer) = crate::skill_grow::memory_pointer(generated_all) {
            base = join_text(&base, &format!("\n{pointer}"));
        }
        // The team part goes last: after the person's own text, which it
        // says wins (UX-RULE-SHARE-3).
        if let Some(part) = crate::skill_grow::team_part(generated_all) {
            base = join_text(&base, &format!("\n{part}"));
        }
        base
    }

    /// Take out of `target`'s own lines the part Wenlan writes after them,
    /// which a file kept, or brought in, may already hold under "My rules"
    /// (or the older "How I work"): that part is written once, after them.
    /// `written_before` is the part Wenlan had written into the file when it
    /// was kept, which marks that part even where no line of it is written
    /// any more. Says whether the own lines changed; refuses a file whose
    /// team part was changed past telling it apart from the person's text.
    pub fn settle_written_part(
        &mut self,
        target: &str,
        generated: &[String],
        written_before: Option<&str>,
        home: &Path,
    ) -> Result<bool> {
        let Some(own) = self.overlays.get(target) else {
            return Ok(false);
        };
        // The team part a kept or brought-in file holds is Wenlan's, never
        // the person's: the current one is found by its exact text, with
        // every other line kept, and an older one by its heading, first
        // words and sentence on which rules win. A part changed past
        // telling apart refuses the file, and nothing is written.
        let own = crate::rulesync_team_part::own_of_brought_in(
            own,
            crate::skill_grow::team_part(generated),
            written_before.and_then(crate::rulesync_team_part::part_of_generated),
        )
        .context(crate::rulesync_team_part::DAMAGED_TEAM_PART)?;
        let own = match written_before {
            Some(part) => rulesync_adopt::kept_own_lines(part, &own),
            None => own,
        };
        let settled =
            rulesync_adopt::kept_own_lines(&self.with_generated(target, "", generated, home), &own);
        if self.overlays.get(target) == Some(&settled) {
            return Ok(false);
        }
        self.overlays.insert(target.to_owned(), settled);
        Ok(true)
    }

    /// Strip the delivered shared and generated layers by occurrence, while
    /// retaining authored changes and their surrounding Markdown. Pointers
    /// and the page rules are generated, so neither is part of the authored base.
    /// The team part Wenlan delivered is found in `live` by its exact text
    /// and left out; the person's lines around it stay theirs. A file whose
    /// team part a tool changed is refused: what is left of it cannot be
    /// told apart from the person's own text (UX-RULE-SHARE-3).
    pub fn authored_overlay(
        &self,
        target: &str,
        delivered_base: &str,
        live: &str,
    ) -> Result<String> {
        let live = rulesync_adopt::generated_header(live).map_or(live, |(body, _)| body);
        // Files delivered before a stored header was dropped still carry it
        // as a line inside the text: compare and bring in without it.
        let live = &without_generated_header_lines(live);
        let authored_base = without_generated_header_lines(&self.authored_rule_text(target));
        let delivered_base = without_generated_header_lines(delivered_base);
        let generated = delivered_base.strip_prefix(&authored_base).unwrap_or("");
        let (live, generated) = match crate::rulesync_team_part::part_of_generated(generated) {
            Some(part) => {
                let placed = crate::rulesync_team_part::place_last(live, part);
                let own = placed
                    .own()
                    .context(crate::rulesync_team_part::DAMAGED_TEAM_PART)?
                    .to_owned();
                (
                    own,
                    crate::rulesync_team_part::without_part(generated, part),
                )
            }
            None => (live.to_owned(), generated),
        };
        let shared = self.shared_rule_text(target);
        let overlay = rulesync_adopt::without_shared(&shared, &live);
        Ok(rulesync_adopt::without_shared(generated, &overlay))
    }

    /// Replace one read-when-needed rule from its canonical document; empty
    /// text removes it.
    pub fn set_read_when_needed(&mut self, name: &str, document: &str) -> Result<()> {
        check_read_when_needed_name(name)?;
        if document.is_empty() {
            self.read_when_needed.remove(name);
        } else {
            self.read_when_needed
                .insert(name.to_owned(), ReadWhenNeeded::parse_document(document)?);
        }
        Ok(())
    }

    pub fn shared_rule_text(&self, target: &str) -> String {
        rulesync_adopt::personal_rule_body(&self.shared, "", target, self.codex_sync_replaced)
    }

    pub fn rule_text(&self, target: &str, generated: &[String], home: &Path) -> Result<String> {
        let base = self.base_rule_text(target, generated, home);
        match self.overrides.get(target) {
            Some(local) => merge_tool_version(local, &base),
            None => Ok(base),
        }
    }

    /// Promote a shared edit in place. For a tool overlay, move just the
    /// edited lines into the shared master and leave its other rules local.
    pub fn promote_tool_edit(&mut self, target: &str, before: &str, edited: &str) -> Result<bool> {
        let original = self.overlays.get(target).map(String::as_str).unwrap_or("");
        let (shared, overlay, added_to_shared) = promote_changes(
            target,
            self.codex_sync_replaced,
            &self.shared,
            original,
            before,
            edited,
        )?;
        let moved_from_overlay = overlay != original;
        let mut shared = shared;
        if added_to_shared {
            // A tool's own part starting with a heading is set off from the
            // shared rules above it, when Wenlan added lines to the shared
            // rules; a blank line the person took out stays out.
            let starts_with_heading = |text: &str| {
                text.lines()
                    .find(|line| !line.trim().is_empty())
                    .is_some_and(is_heading_line)
            };
            let eol = if shared.ends_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            if !shared.is_empty()
                && !shared.ends_with("\n\n")
                && !shared.ends_with("\n\r\n")
                && (starts_with_heading(&overlay)
                    || self
                        .overlays
                        .iter()
                        .filter(|(tool, _)| tool.as_str() != target)
                        .any(|(_, text)| starts_with_heading(text)))
            {
                shared.push_str(eol);
            }
        }
        self.shared = shared;
        if moved_from_overlay {
            self.overlays.insert(target.to_owned(), overlay);
        }
        Ok(moved_from_overlay)
    }
}

pub fn join_text(first: &str, second: &str) -> String {
    if first.is_empty() || second.is_empty() || first.ends_with('\n') {
        format!("{first}{second}")
    } else {
        format!("{first}\n{second}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineChange {
    pub start: usize,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

fn bounded_lines(before: &[&str], after: &[&str]) -> bool {
    // Prevent a local tool's accidental huge file from allocating an unbounded
    // LCS table. Large files stay untouched and can be reviewed separately.
    before.len().saturating_mul(after.len()) <= 4_000_000
}

pub fn line_changes(before: &str, after: &str) -> Result<Vec<LineChange>> {
    let before: Vec<_> = before.split_inclusive('\n').collect();
    let after: Vec<_> = after.split_inclusive('\n').collect();
    Ok(changed_line_ranges(&before, &after)?
        .into_iter()
        .map(|(old, new)| LineChange {
            start: old.start,
            removed: before[old].iter().map(ToString::to_string).collect(),
            added: after[new].iter().map(ToString::to_string).collect(),
        })
        .collect())
}

fn changed_line_ranges(
    before: &[&str],
    after: &[&str],
) -> Result<Vec<(Range<usize>, Range<usize>)>> {
    let prefix = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old = &before[prefix..before.len() - suffix];
    let new = &after[prefix..after.len() - suffix];
    ensure!(
        bounded_lines(old, new),
        "too many changed lines to compare safely"
    );
    let pairs = crate::authorship::lcs_pairs(old, new);
    let mut changes = Vec::new();
    let (mut previous_old, mut previous_new) = (0, 0);
    for (i, j) in pairs
        .into_iter()
        .chain(std::iter::once((old.len(), new.len())))
    {
        if (i, j) != (previous_old, previous_new) {
            changes.push((
                prefix + previous_old..prefix + i,
                prefix + previous_new..prefix + j,
            ));
        }
        previous_old = i + 1;
        previous_new = j + 1;
    }
    Ok(changes)
}

pub fn describe_change(path: &str, before: &str, after: &str) -> (usize, usize, String) {
    let Ok(changes) = line_changes(before, after) else {
        return (0, 0, "Too many changed lines for a safe preview.\n".into());
    };
    describe_line_changes(path, changes, before, after)
}

/// A command or subagent is approved as one file. Show a whole-file
/// replacement when computing a granular edit would exceed the diff budget.
pub fn describe_personal_file_change(path: &str, before: &str, after: &str) -> String {
    let crlf = "\r\n";
    if before.contains(crlf) && before.replace(crlf, "\n") == after {
        return format!(
            "Converted {} CRLF line endings to LF.\n",
            before.matches(crlf).count()
        );
    }
    if after.contains(crlf) && after.replace(crlf, "\n") == before {
        return format!(
            "Converted {} LF line endings to CRLF.\n",
            after.matches(crlf).count()
        );
    }
    let changes = line_changes(before, after).unwrap_or_else(|_| {
        vec![LineChange {
            start: 0,
            removed: before.split_inclusive('\n').map(str::to_owned).collect(),
            added: after.split_inclusive('\n').map(str::to_owned).collect(),
        }]
    });
    describe_line_changes(path, changes, before, after).2
}

fn describe_line_changes(
    path: &str,
    changes: Vec<LineChange>,
    before: &str,
    after: &str,
) -> (usize, usize, String) {
    if changes.is_empty() {
        return (0, 0, String::new());
    }
    let mut diff = format!("--- {path}\n+++ {path}\n");
    // Scan each whole side so a changed line inside a private key stays hidden
    // even when the block delimiters are outside the hunk.
    let old_keys = credentials::credential_line_numbers(before);
    let new_keys = credentials::credential_line_numbers(after);
    let (mut added, mut removed) = (0, 0);
    for change in changes {
        let old_line = change.start + usize::from(!change.removed.is_empty());
        let new_line = change.start + added - removed + usize::from(!change.added.is_empty());
        diff.push_str(&format!(
            "@@ -{old_line},{} +{new_line},{} @@\n",
            change.removed.len(),
            change.added.len()
        ));
        let new_start = change.start + added - removed;
        removed += change.removed.len();
        added += change.added.len();
        for (prefix, lines, start, keys) in [
            ('-', change.removed, change.start, &old_keys),
            ('+', change.added, new_start, &new_keys),
        ] {
            for (offset, line) in lines.into_iter().enumerate() {
                diff.push(prefix);
                if keys.binary_search(&(start + offset + 1)).is_ok()
                    || crate::rulesync_settings::personal::url_has_key(&line)
                {
                    diff.push_str("[redacted]");
                    if line.ends_with('\n') {
                        diff.push('\n');
                    }
                } else {
                    diff.push_str(&line);
                }
                if !line.ends_with('\n') {
                    diff.push_str("\n\\ No newline at end of file\n");
                }
            }
        }
    }
    (added, removed, diff)
}

/// Both sides changed the same lines in different ways.
#[derive(Debug, thiserror::Error)]
#[error("the master and this tool changed the same lines")]
pub struct RuleTextConflict;

/// A tool's own version (`local`) merged into `now`, the text Wenlan would
/// write without it. The team part is never part of a tool's own version:
/// it is left out of each side before the merge, and the team part of `now`
/// is put last (UX-RULE-SHARE-3). So the team part arriving, changing or
/// going never clashes with a line the person added at the end.
pub fn merge_tool_version(local: &LocalText, now: &str) -> Result<String> {
    use crate::rulesync_team_part::split_part;
    let (now_own, part) = split_part(now);
    let merged = merge_rule_text(
        split_part(&local.base).0,
        split_part(&local.edited).0,
        now_own,
    )?;
    Ok(match part {
        Some(part) => join_text(&merged, &format!("\n{part}")),
        None => merged,
    })
}

/// Apply both sets of changes to a common ancestor. Overlapping changes
/// require consent when they disagree rather than guessing how to combine them.
pub fn merge_rule_text(base: &str, left: &str, right: &str) -> Result<String> {
    if left == base || left == right {
        return Ok(right.into());
    }
    if right == base {
        return Ok(left.into());
    }
    let mut changes = line_changes(base, left)?;
    for change in line_changes(base, right)? {
        if changes.contains(&change) {
            continue;
        }
        let end = change.start + change.removed.len();
        if changes.iter().any(|earlier| {
            let earlier_end = earlier.start + earlier.removed.len();
            earlier.start < end && change.start < earlier_end || earlier.start == change.start
        }) {
            return Err(RuleTextConflict.into());
        }
        changes.push(change);
    }
    changes.sort_by_key(|change| change.start);
    Ok(apply_rule_text_changes(base, changes))
}

fn apply_rule_text_changes(base: &str, changes: Vec<LineChange>) -> String {
    let lines: Vec<_> = base.split_inclusive('\n').collect();
    let (mut result, mut at) = (String::new(), 0);
    for change in changes {
        for line in lines[at..change.start]
            .iter()
            .copied()
            .chain(change.added.iter().map(String::as_str))
        {
            rulesync_adopt::append_text(&mut result, line);
        }
        at = change.start + change.removed.len();
    }
    for line in &lines[at..] {
        rulesync_adopt::append_text(&mut result, line);
    }
    result
}

fn promote_changes(
    target: &str,
    codex_sync_replaced: bool,
    shared: &str,
    overlay: &str,
    before: &str,
    edited: &str,
) -> Result<(String, String, bool)> {
    let base = rulesync_adopt::personal_rule_body(shared, overlay, target, codex_sync_replaced);
    let header_line_count = rulesync_adopt::personal_rule_body("", "", target, codex_sync_replaced)
        .split_inclusive('\n')
        .count();
    let shared_end = rulesync_adopt::personal_rule_body(shared, "", target, codex_sync_replaced)
        .split_inclusive('\n')
        .count();
    let base_lines: Vec<_> = base.split_inclusive('\n').collect();
    let before_lines: Vec<_> = before.split_inclusive('\n').collect();
    let mut before_to_base = vec![None; before_lines.len()];
    let mut base_at = 0;
    let mut before_at = 0;
    for change in line_changes(&base, before)? {
        let unchanged = change.start - base_at;
        for offset in 0..unchanged {
            before_to_base[before_at + offset] = Some(base_at + offset);
        }
        base_at = change.start + change.removed.len();
        before_at += unchanged + change.added.len();
    }
    for offset in 0..base_lines.len() - base_at {
        before_to_base[before_at + offset] = Some(base_at + offset);
    }
    ensure!(before_at + base_lines.len() - base_at == before_lines.len());
    let mut shared: Vec<String> = shared.split_inclusive('\n').map(str::to_owned).collect();
    let mut overlay: Vec<String> = overlay.split_inclusive('\n').map(str::to_owned).collect();
    let mut changes_to_shared = Vec::new();
    for change in line_changes(before, edited)?.into_iter().rev() {
        if !change.removed.is_empty() {
            let mapped: Vec<_> = (change.start..change.start + change.removed.len())
                .map(|before_at| before_to_base.get(before_at).copied().flatten())
                .collect();
            let base_at = mapped
                .first()
                .copied()
                .flatten()
                .context("this change includes text outside the authored rules")?;
            ensure!(
                mapped
                    .iter()
                    .enumerate()
                    .all(|(offset, at)| *at == Some(base_at + offset)),
                "this change does not map to one authored rule section"
            );
            let end = base_at + change.removed.len();
            ensure!(
                base_at >= header_line_count,
                "this change targets the managed tool header"
            );
            if base_at < shared_end {
                ensure!(
                    end <= shared_end,
                    "this change crosses the shared and tool overlay boundary"
                );
                let at = base_at - header_line_count;
                ensure!(at + change.removed.len() <= shared.len());
                shared.splice(at..at + change.removed.len(), change.added);
                continue;
            }
            let at = base_at - shared_end;
            ensure!(at + change.removed.len() <= overlay.len());
            overlay.drain(at..at + change.removed.len());
        }
        if !change.added.is_empty() {
            changes_to_shared.push(change.added);
        }
    }
    let added = !changes_to_shared.is_empty();
    for addition in changes_to_shared.into_iter().rev() {
        add_to_shared(&mut shared, addition);
    }
    Ok((shared.concat(), overlay.concat(), added))
}

fn is_heading_line(line: &str) -> bool {
    let line = line.trim();
    let rest = line.trim_start_matches('#');
    rest.len() < line.len() && (rest.is_empty() || rest.starts_with(char::is_whitespace))
}

/// Put added lines with the shared rules: after the last rule, ahead of any
/// headings the shared text ends with, and never touching a heading, so the
/// lines stay a list under their own section.
fn add_to_shared(shared: &mut Vec<String>, addition: Vec<String>) {
    let eol = |line: &str| if line.ends_with("\r\n") { "\r\n" } else { "\n" };
    if let Some(last) = shared.last() {
        if !last.ends_with('\n') {
            let ending = if shared.len() > 1 {
                eol(&shared[shared.len() - 2])
            } else {
                "\n"
            };
            shared.last_mut().unwrap().push_str(ending);
        }
    }
    let skipped = shared
        .iter()
        .rev()
        .take_while(|line| line.trim().is_empty() || is_heading_line(line))
        .count();
    let mut at = shared.len();
    let trailer = &shared[shared.len() - skipped..];
    if skipped < shared.len() && !trailer.is_empty() {
        at = shared.len() - skipped;
        let mut tail = addition;
        // The first line the lines were put ahead of is blank or a heading;
        // a heading is set off. Only blanks: the lines join the list and the
        // blanks stay after it.
        if is_heading_line(&shared[at]) {
            let ending = eol(&shared[at]);
            tail.push(ending.to_owned());
        }
        shared.splice(at..at, tail);
        return;
    }
    if shared.last().is_some_and(|line| is_heading_line(line)) {
        let ending = eol(&shared[shared.len() - 1]);
        shared.push(ending.to_owned());
        at = shared.len();
    }
    shared.splice(at..at, addition);
}

pub fn write_root_rule(input: &Path, text: &str) -> Result<()> {
    write_named_root_rule(input, "wenlan", text)
}

pub fn write_named_root_rule(input: &Path, name: &str, text: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "invalid staged rule name"
    );
    let rules = input.join("rules");
    fs::create_dir_all(&rules)?;
    fs::write(
        rules.join(format!("{name}.md")),
        format!("---\nroot: true\n---\n{text}"),
    )?;
    Ok(())
}

#[path = "rulesync_personal_share.rs"]
pub mod sharing;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rulesync_authored_overlay_ignores_generated_header() {
        let mut master: PersonalMaster = serde_json::from_str(
            r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#,
        )
        .unwrap();
        master.shared = "Shared rule.\n".into();
        let live = "<!-- Generated from ~/.agents/AGENTS.md. Edit the canonical source and reinstall this payload. -->\nShared rule.\n";
        assert_eq!(
            master
                .authored_overlay("cursor", &master.shared, live)
                .unwrap(),
            ""
        );
    }

    #[test]
    fn rulesync_authored_overlay_matches_a_base_delivered_with_the_header() {
        let header = "<!-- Generated from ~/.agents/AGENTS.md. Edit the canonical source and reinstall this payload. -->\n";
        let mut master: PersonalMaster = serde_json::from_str(
            r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#,
        )
        .unwrap();
        master.shared = "Shared rule.\n".into();
        master
            .overlays
            .insert("cursor".into(), "Cursor rule.\n".into());
        let authored = master.authored_rule_text("cursor");
        let old = authored.replacen("Cursor rule.\n", &format!("{header}Cursor rule.\n"), 1);
        assert_ne!(old, authored, "{authored}");
        let delivered = format!("{old}\nGenerated pointer.\n");
        let live = format!("{delivered}Own new line.\n");
        let overlay = master
            .authored_overlay("cursor", &delivered, &live)
            .unwrap();
        assert!(overlay.contains("Own new line."), "{overlay}");
        assert!(!overlay.contains("Generated"), "{overlay}");
    }

    #[test]
    fn rulesync_deserialize_overlays_strips_generated_header() {
        let json = r#"{"shared":"","overlays":{"cursor":"<!-- Generated from ~/.agents/AGENTS.md. Edit the canonical source and reinstall this payload. -->\n\n","other":"Cursor rule.\n"},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#;
        let master: PersonalMaster = serde_json::from_str(json).unwrap();
        assert_eq!(master.overlays["cursor"], "");
        assert_eq!(master.overlays["other"], "Cursor rule.\n");
    }

    /// Refusals name a tool by its agent id from wenlan-types; it must be
    /// the id `wenlan rules use-shared-again` accepts.
    #[test]
    fn every_personal_target_agent_id_matches_its_tool() {
        for target in PERSONAL_TARGETS {
            assert_eq!(target.tool.agent_id(), target.agent, "{}", target.id);
        }
    }

    #[test]
    fn rulesync_read_when_needed_defaults_and_round_trips() {
        let old =
            r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#;
        let mut master: PersonalMaster = serde_json::from_str(old).unwrap();
        assert!(master.read_when_needed.is_empty());
        assert!(serde_json::to_value(&master)
            .unwrap()
            .get("read_when_needed")
            .is_none());
        master.read_when_needed.insert(
            "pr-proof".into(),
            ReadWhenNeeded {
                when: "Before opening a pull request".into(),
                body: "Review the evidence.\n".into(),
                only: BTreeSet::new(),
            },
        );
        let value = serde_json::to_value(&master).unwrap();
        assert!(value["read_when_needed"]["pr-proof"].get("only").is_none());
        let restored: PersonalMaster = serde_json::from_value(value).unwrap();
        assert_eq!(restored.read_when_needed, master.read_when_needed);
    }

    #[test]
    fn rulesync_read_when_needed_document_round_trips_and_is_bounded() {
        let item = ReadWhenNeeded::parse_document(
            "When: Before opening a pull request\nOnly: codexcli, claudecode\n\nReview the evidence.\r\n\n\n",
        )
        .unwrap();
        assert_eq!(item.when, "Before opening a pull request");
        assert_eq!(item.body, "Review the evidence.\n");
        assert_eq!(
            item.document(),
            "When: Before opening a pull request\nOnly: claudecode, codexcli\n\nReview the evidence.\n"
        );
        assert_eq!(
            ReadWhenNeeded::parse_document(&item.document()).unwrap(),
            item
        );
        for bad in [
            "Review the evidence.\n",
            "When:\n\nbody\n",
            "When: a\n\n",
            "When: a\nOnly: nosuchtool\n\nbody\n",
        ] {
            assert!(ReadWhenNeeded::parse_document(bad).is_err(), "{bad:?}");
        }
        let long_when = format!("When: {}\n\nbody\n", "w".repeat(201));
        assert!(ReadWhenNeeded::parse_document(&long_when).is_err());
        let long_body = format!("When: a\n\n{}\n", "b".repeat(64 * 1024));
        assert!(ReadWhenNeeded::parse_document(&long_body).is_err());
        let edge = format!("When: a\n\n{}", "b".repeat(64 * 1024 - 1));
        assert!(ReadWhenNeeded::parse_document(&edge).is_ok());
        for bad in ["", "Pr", "a/b", "a.b", "..", &"a".repeat(65)] {
            assert!(check_read_when_needed_name(bad).is_err(), "{bad:?}");
        }
        assert!(check_read_when_needed_name("pr-proof-2").is_ok());
    }

    #[test]
    fn rulesync_read_when_needed_pointers_are_generated_not_authored() {
        let mut master = PersonalMaster {
            shared: "Shared rule.\n".into(),
            overlays: BTreeMap::from([("codexcli".into(), "Codex rule.\n".into())]),
            ..serde_json::from_str(
                r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#,
            )
            .unwrap()
        };
        master
            .set_read_when_needed("pr-proof", "When: Before a PR\n\nShow the evidence.\n")
            .unwrap();
        let home = Path::new("/home/person");
        let generated = ["Prefer tests.".to_owned()];
        let base = master.base_rule_text("codexcli", &generated, home);
        let file = home.join(read_when_needed_path("pr-proof"));
        let pointer = format!("- Before a PR, read {}\n", file.display());
        assert!(base.contains(&format!("## Read when needed\n\n{pointer}")));
        assert!(base.find("Read when needed") < base.find("## My rules\n\n- Prefer tests."));
        assert!(!base.contains("How I work"), "{base}");
        assert!(base.starts_with(&master.authored_rule_text("codexcli")));
        // A tool the item is not for gets no section.
        master.read_when_needed.get_mut("pr-proof").unwrap().only =
            BTreeSet::from(["claudecode".to_owned()]);
        assert!(!master
            .base_rule_text("codexcli", &generated, home)
            .contains("Read when needed"));
        master.read_when_needed.get_mut("pr-proof").unwrap().only = BTreeSet::new();

        // A line the person adds inside the tool file is the only text kept.
        let live = base.replacen("Codex rule.\n", "Codex rule.\nAdded by hand.\n", 1);
        let overlay = master.authored_overlay("codexcli", &base, &live).unwrap();
        assert_eq!(overlay, "Codex rule.\nAdded by hand.\n");
        let appended = format!("{base}Added at the end.\n");
        assert!(master
            .authored_overlay("codexcli", &base, &appended)
            .unwrap()
            .ends_with("Added at the end.\n"));
        assert!(!master
            .authored_overlay("codexcli", &base, &appended)
            .unwrap()
            .contains("pr-proof"));
    }

    /// UX-RULE-SHARE-3: the team part is written last, after the person's
    /// own text and the generated sections, and never becomes the person's:
    /// the overlay and a kept file's own lines leave it out. A line written
    /// after it stays the person's; a changed team part is refused.
    /// UX-MEM-8: every tool's rule file gets one line on where remembered
    /// facts are, after the person's own text and before the team part; a
    /// tool's own edit around it stays the person's, and the line holds no
    /// fact and names no tool.
    #[test]
    fn ux_mem_8_rule_file_points_to_remembered_facts() {
        use crate::rulesync_team_part::team_section;
        use crate::skill_grow::{memory_pointer_entry, MEMORY_POINTER_LINE};
        let master = PersonalMaster {
            shared: "Shared rule.\n".into(),
            overlays: BTreeMap::from([("codexcli".into(), "Codex rule.\n".into())]),
            ..serde_json::from_str(
                r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#,
            )
            .unwrap()
        };
        let home = Path::new("/home/person");
        let part = team_section("Fixture team", "2026-12-09", "- Write the test first.\n");
        let generated = [
            crate::skill_grow::team_part_entry(&part),
            memory_pointer_entry(),
            "Prefer tests.".to_owned(),
        ];
        for target in ["claudecode", "codexcli", "cursor"] {
            let base = master.base_rule_text(target, &generated, home);
            assert_eq!(base.matches(MEMORY_POINTER_LINE).count(), 1, "{base}");
            assert!(base.contains("\n## Facts from earlier work\n\n"), "{base}");
            assert!(base.find("## My rules") < base.find(MEMORY_POINTER_LINE));
            assert!(base.ends_with(&part), "{base}");
            assert!(!base.contains("wenlan-memory-pointer"), "{base}");
        }
        assert!(!MEMORY_POINTER_LINE.contains("Claude") && !MEMORY_POINTER_LINE.contains("Codex"));
        assert!(MEMORY_POINTER_LINE.contains("recall"));
        // A line the tool adds is the person's; the pointer is not.
        let base = master.base_rule_text("codexcli", &generated, home);
        let live = base.replacen("Codex rule.\n", "Codex rule.\nAdded by hand.\n", 1);
        let overlay = master.authored_overlay("codexcli", &base, &live).unwrap();
        assert_eq!(overlay, "Codex rule.\nAdded by hand.\n");
        // A checkout's own file leaves it to the home file, as the team part.
        let lines = crate::skill_grow::generated_rule_lines(&generated);
        assert_eq!(lines, vec!["Prefer tests.".to_owned()]);
    }

    #[test]
    fn rulesync_team_part_is_last_and_never_the_persons() {
        use crate::rulesync_team_part::{team_section, TEAM_RULES_LAYERING};
        let mut master = PersonalMaster {
            shared: "Shared rule.\n".into(),
            overlays: BTreeMap::from([("codexcli".into(), "Codex rule.\n".into())]),
            ..serde_json::from_str(
                r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#,
            )
            .unwrap()
        };
        let home = Path::new("/home/person");
        let part = team_section("Fixture team", "2026-12-09", "- Write the test first.\n");
        let generated = [
            crate::skill_grow::team_part_entry(&part),
            "Prefer tests.".to_owned(),
        ];
        let base = master.base_rule_text("codexcli", &generated, home);
        assert!(
            base.starts_with(&master.authored_rule_text("codexcli")),
            "{base}"
        );
        assert!(base.ends_with(&part), "{base}");
        assert!(base.contains(TEAM_RULES_LAYERING), "{base}");
        assert!(!base.contains("wenlan-team-part"), "{base}");
        assert_eq!(base.matches("Write the test first.").count(), 1, "{base}");

        // A tool adds a line of its own: only its own is kept.
        let live = base.replacen("Codex rule.\n", "Codex rule.\nAdded by hand.\n", 1);
        let overlay = master.authored_overlay("codexcli", &base, &live).unwrap();
        assert_eq!(overlay, "Codex rule.\nAdded by hand.\n");
        // A line after the team part is the person's too, never lost.
        let appended = format!("{base}Added at the end.\n");
        let overlay = master
            .authored_overlay("codexcli", &base, &appended)
            .unwrap();
        assert!(overlay.contains("Added at the end.\n"), "{overlay}");
        assert!(!overlay.contains("Write the test first."), "{overlay}");
        // A team rule a tool rewrote is refused, never read as the person's.
        let edited = base.replace("Write the test first.", "Skip the tests.");
        let refused = master
            .authored_overlay("codexcli", &base, &edited)
            .unwrap_err();
        assert!(
            refused
                .to_string()
                .contains(crate::rulesync_team_part::DAMAGED_TEAM_PART),
            "{refused}"
        );

        // A file kept or brought in that already holds a team part keeps
        // only the person's own lines.
        master
            .overlays
            .insert("codexcli".into(), format!("Codex rule.\n\n{part}"));
        assert!(master
            .settle_written_part("codexcli", &generated, None, home)
            .unwrap());
        assert_eq!(master.overlays["codexcli"].trim_end(), "Codex rule.");
        // Off: the part goes and the person's text stays as it was.
        let off = master.base_rule_text("codexcli", &generated[1..], home);
        assert!(!off.contains("Team rules for"), "{off}");
        assert!(
            off.starts_with(&master.authored_rule_text("codexcli")),
            "{off}"
        );
    }

    /// UX-RULE-SHARE-3: a kept file whose earlier team part is on record
    /// keeps every line of the person's around it, also one written after
    /// it, when the team's rules changed since.
    #[test]
    fn rulesync_team_part_on_record_keeps_the_persons_line_after_it() {
        use crate::rulesync_team_part::team_section;
        let mut master = PersonalMaster {
            overlays: BTreeMap::new(),
            ..serde_json::from_str(
                r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#,
            )
            .unwrap()
        };
        let home = Path::new("/home/person");
        let generated = |part: &str| {
            [
                crate::skill_grow::team_part_entry(part),
                "Prefer tests.".to_owned(),
            ]
        };
        let earlier = generated(&team_section(
            "Fixture team",
            "2026-12-01",
            "- Write the test first.\n",
        ));
        let current_part = team_section("Fixture team", "2026-12-09", "- Read the diff.\n");
        let current = generated(&current_part);
        let written_before = master.with_generated("codexcli", "", &earlier, home);
        master.overlays.insert(
            "codexcli".into(),
            format!("Codex rule.\n{written_before}- my line\n"),
        );
        master
            .settle_written_part("codexcli", &current, Some(&written_before), home)
            .unwrap();
        let own = &master.overlays["codexcli"];
        assert_eq!(own.matches("- my line").count(), 1, "{own}");
        assert!(!own.contains("Write the test first."), "{own}");
        let text = master.base_rule_text("codexcli", &current, home);
        assert_eq!(text.matches("- my line").count(), 1, "{text}");
        assert!(text.ends_with(&current_part), "{text}");
        assert!(text.find("- my line") < text.find(&current_part), "{text}");
        assert!(!text.contains("Write the test first."), "{text}");
    }

    #[test]
    fn rulesync_team_part_on_record_edited_refuses_rather_than_drop_the_persons_lines() {
        use crate::rulesync_team_part::team_section;
        let mut master = PersonalMaster {
            overlays: BTreeMap::new(),
            ..serde_json::from_str(
                r#"{"shared":"","overlays":{},"codex_sync_replaced":false,"skills":[],"overrides":{}}"#,
            )
            .unwrap()
        };
        let home = Path::new("/home/person");
        let generated = |part: &str| {
            [
                crate::skill_grow::team_part_entry(part),
                "Prefer tests.".to_owned(),
            ]
        };
        let earlier = generated(&team_section(
            "Fixture team",
            "2026-12-01",
            "- Write the test first.\n",
        ));
        let current = generated(&team_section(
            "Fixture team",
            "2026-12-09",
            "- Read the diff.\n",
        ));
        let written_before = master.with_generated("codexcli", "", &earlier, home);
        // The person fixed a word in one of the earlier team rules and added
        // a line of their own after the part.
        let edited = written_before.replace("Write the test first.", "Write the tests first.");
        assert_ne!(edited, written_before);
        let kept = format!("Codex rule.\n{edited}- my line\n");
        master.overlays.insert("codexcli".into(), kept.clone());
        assert!(master
            .settle_written_part("codexcli", &current, Some(&written_before), home)
            .is_err());
        assert_eq!(master.overlays["codexcli"], kept);
    }

    #[test]
    fn rulesync_preview_shortens_only_wenlans_pointer_lines_in_both_diffs() {
        let home = Path::new("/home/ada");
        let pointer = read_when_needed_pointer(
            "Before a pull request",
            &home.join(read_when_needed_path("pr-proof")),
        );
        let diff = format!(
            "--- f\n+++ f\n@@ -1,1 +1,3 @@\n-Keep /home/ada/.wenlan/rules/pr-proof.md as text\n+{pointer}\n+{pointer}.bak\n"
        );
        let change = |text_diff| AdoptionChange {
            path: ".claude/CLAUDE.md".into(),
            added: 2,
            removed: 1,
            diff: diff.clone(),
            tool: None,
            notice_codes: Vec::new(),
            text_diff,
        };
        let mut plan = AdoptionPlan {
            files: vec![
                change(Some(AdoptionTextDiff::FileText)),
                // A linked rule file: the app shows the extracted text diff.
                change(Some(AdoptionTextDiff::Extracted { diff: diff.clone() })),
            ],
            read_when_needed: vec![AdoptionReadWhenNeeded {
                name: "pr-proof".into(),
                when: "Before a pull request".into(),
                text: "Show the proof.\n".into(),
                path: ".wenlan/rules/pr-proof.md".into(),
            }],
            ..serde_json::from_str(r#"{"token":"t","files":[]}"#).unwrap()
        };
        shorten_read_when_needed_pointers(&mut plan, home);
        let shown = format!(
            "--- f\n+++ f\n@@ -1,1 +1,3 @@\n-Keep /home/ada/.wenlan/rules/pr-proof.md as text\n+- Before a pull request, read ~/.wenlan/rules/pr-proof.md\n+{pointer}.bak\n"
        );
        assert_eq!(plan.files[0].diff, shown);
        assert_eq!(plan.files[1].diff, shown);
        assert_eq!(
            plan.files[1].text_diff,
            Some(AdoptionTextDiff::Extracted { diff: shown })
        );
    }

    #[test]
    fn rulesync_read_when_needed_pointer_uses_the_native_path_form() {
        let windows = Path::new(r"C:\Users\person\.wenlan\rules\pr-proof.md");
        assert_eq!(
            read_when_needed_pointer("Before a pull request", windows),
            r"- Before a pull request, read C:\Users\person\.wenlan\rules\pr-proof.md"
        );
        // A "when" written as a sentence does not end in "., read".
        let path = Path::new("/home/ada/.wenlan/rules/acpx.md");
        for when in [
            "Before a cross-family route.",
            "Before a cross-family route; ",
            "Before a cross-family route:",
        ] {
            assert_eq!(
                read_when_needed_pointer(when, path),
                "- Before a cross-family route, read /home/ada/.wenlan/rules/acpx.md",
                "{when}"
            );
        }
        assert_eq!(
            read_when_needed_path("pr-proof"),
            Path::new(".wenlan").join("rules").join("pr-proof.md")
        );
    }

    #[test]
    fn rulesync_switch_is_never_read_from_the_real_data_root_in_tests() {
        temp_env::with_vars(
            [
                ("WENLAN_DATA_DIR", None::<&str>),
                ("ORIGIN_DATA_DIR", None::<&str>),
                ("WENLAN_RULESYNC", None::<&str>),
            ],
            || {
                let real = dirs::data_local_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("wenlan");
                assert!(!switch_path().starts_with(real));
            },
        );
    }

    #[test]
    fn rulesync_preview_names_tools_that_get_new_files() {
        let home = tempfile::tempdir().unwrap();
        for (path, text) in [
            (".agents/AGENTS.md", "Rule.\n"),
            (".claude/CLAUDE.md", "@~/.agents/AGENTS.md\n"),
            (".gemini/note", "x"),
        ] {
            let path = home.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let plan = plan_adoption(home.path()).unwrap();
        assert_eq!(
            plan.new_files,
            vec![AdoptionNewFiles {
                tool: "Gemini CLI".into(),
                files: 1
            }]
        );
        fs::write(home.path().join(".gemini/GEMINI.md"), "Rule.\n").unwrap();
        assert!(plan_adoption(home.path()).unwrap().new_files.is_empty());
    }

    #[test]
    fn rulesync_adoption_imports_installed_overlays_and_skips_missing_tools() {
        let home = tempfile::tempdir().unwrap();
        for (path, text) in [
            (".agents/AGENTS.md", "Shared rule.\n"),
            (".gemini/GEMINI.md", "Shared rule.\nGemini only.\n"),
            (
                ".gemini/config/GEMINI.md",
                "Shared rule.\nAntigravity only.\n",
            ),
            (
                ".copilot/copilot-instructions.md",
                "Shared rule.\nCopilot only.\n",
            ),
        ] {
            let path = home.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let adoption = discover_adoption(home.path()).unwrap();
        assert_eq!(
            adoption.overlays,
            BTreeMap::from([
                ("geminicli".into(), "Shared rule.\nGemini only.\n".into()),
                (
                    "antigravity-ide".into(),
                    "Shared rule.\nAntigravity only.\n".into()
                ),
                ("copilotcli".into(), "Shared rule.\nCopilot only.\n".into()),
            ])
        );
        let plan = adoption_plan(&adoption).unwrap();
        assert!(adoption.shared.is_empty());
        assert_eq!(plan.rule_lines, Some(6));
        assert_eq!(plan.files.len(), 3);
        assert_eq!(plan.notes.len(), plan.note_codes.len());
        assert_eq!(plan.skipped_tools.len(), plan.skipped_tool_codes.len());
        assert!(plan.rule_sources.is_empty());
        assert!(plan
            .note_codes
            .iter()
            .any(|note| note.code == Code::PersonalImportNotes));
        assert!(plan
            .note_codes
            .iter()
            .any(|note| note.code == Code::IgnoreUnsupported));
        for tool in ["Claude Code", "Codex", "Cursor", "OpenCode", "Muse Code"] {
            assert!(plan
                .skipped_tool_codes
                .contains(&RulesSetupNotice::for_tool(Code::ToolMissing, tool)));
            assert!(plan
                .notes
                .iter()
                .any(|note| note.starts_with(&format!("Skipped {tool} "))));
        }
        assert!(!home.path().join(".cursor").exists());
        assert!(!home.path().join(".config").exists());
    }

    #[test]
    fn ux_cli_8_adoption_does_not_create_an_empty_rule_file_for_an_installed_tool() {
        for shared in ["", "\n \t\n", "\u{2003}\n"] {
            let home = tempfile::tempdir().unwrap();
            fs::create_dir_all(home.path().join(".claude")).unwrap();
            fs::create_dir_all(home.path().join(".agents")).unwrap();
            fs::write(home.path().join(".agents/AGENTS.md"), shared).unwrap();

            let adoption = discover_adoption(home.path()).unwrap();
            let no_op = &adoption.files[Path::new(".claude/CLAUDE.md")];
            assert!(matches!(no_op.before, AdoptionEntry::Missing));
            assert!(matches!(no_op.after, AdoptionEntry::Missing), "{shared:?}");
            assert!(adoption.overlays.contains_key("claudecode"));

            let plan = adoption_plan(&adoption).unwrap();
            assert_eq!(plan.rule_lines, Some(0));
            assert!(!plan
                .files
                .iter()
                .any(|file| file.path == ".claude/CLAUDE.md"));
            assert!(plan.new_files.is_empty());
            assert!(plan
                .tools
                .iter()
                .any(|tool| tool.name == "Claude Code" && tool.rule_files == 0));
        }
    }

    /// Wenlan removed and installed again finds the pointer it wrote last time.
    /// Taken for the person's rule, it would be written a second time.
    #[test]
    fn ux_cli_8_the_pointer_an_earlier_wenlan_left_is_not_brought_in() {
        let pointer = crate::skill_grow::memory_pointer_section();
        for (file, own) in [
            (pointer.clone(), ""),
            (format!("{pointer}\n{pointer}"), ""),
            (
                format!("Prefer tests.\n\n{pointer}\n## After\n\nMine.\n"),
                "Prefer tests.\n\n## After\n\nMine.\n",
            ),
            (
                format!("Prefer tests.\n\n{pointer}\n    indented\n"),
                "Prefer tests.\n\n    indented\n",
            ),
        ] {
            let home = tempfile::tempdir().unwrap();
            fs::create_dir_all(home.path().join(".claude")).unwrap();
            fs::write(home.path().join(".claude/CLAUDE.md"), &file).unwrap();

            let adoption = discover_adoption(home.path()).unwrap();
            let brought = format!("{}{}", adoption.shared, adoption.overlays["claudecode"]);
            assert_eq!(brought, own, "{file}");
            // The file as it was is still what an undo puts back.
            let kept = &adoption.files[Path::new(".claude/CLAUDE.md")].before;
            assert!(matches!(kept, AdoptionEntry::File(bytes) if *bytes == file.as_bytes()));
        }

        let windows = format!("Prefer tests.\n\n{pointer}\nMine.\n").replace('\n', "\r\n");
        assert_eq!(
            crate::skill_grow::without_memory_pointer(&windows),
            "Prefer tests.\r\n\r\nMine.\r\n"
        );

        // The same pointer in a file the rules import.
        let home = tempfile::tempdir().unwrap();
        fs::create_dir_all(home.path().join(".claude")).unwrap();
        fs::write(home.path().join(".claude/CLAUDE.md"), "@mine.md\n").unwrap();
        let mine = format!("Prefer tests.\n\n{pointer}");
        fs::write(home.path().join(".claude/mine.md"), mine).unwrap();
        let adoption = discover_adoption(home.path()).unwrap();
        let brought = format!("{}{}", adoption.shared, adoption.overlays["claudecode"]);
        assert_eq!(brought, "Prefer tests.\n");
    }

    #[test]
    fn rulesync_adoption_plan_codes_keep_terminal_diagnostics_and_supply_tool_names() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        for (path, bytes) in [
            (".agents/skills/shared/SKILL.md", &b"A shared skill.\n"[..]),
            (".claude/skills/no-entry/local.txt", &b"Some file.\n"[..]),
            (".claude/commands/確認.md", &b"A native command.\n"[..]),
            (".gemini/config/workflows/old.md", &b"Old workflow.\n"[..]),
        ] {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let plan = plan_adoption(home).unwrap();
        for (path, code, tool) in [
            (".agents/skills/shared", Code::SharedSkill, None),
            (
                ".claude/skills/no-entry",
                Code::SkillEntryMissing,
                Some("Claude Code"),
            ),
            (
                ".claude/commands/確認.md",
                Code::PersonalName,
                Some("Claude Code"),
            ),
            (
                ".gemini/config/workflows",
                Code::LegacyWorkflow,
                Some("Antigravity"),
            ),
        ] {
            assert!(
                plan.skipped_files.iter().any(|file| file == path),
                "{plan:?}"
            );
            let file = plan.files.iter().find(|file| file.path == path).unwrap();
            assert_eq!(file.notice_codes, [code]);
            assert!(file.diff.starts_with("Skipped"));
            assert_eq!(file.tool.as_ref().map(|tool| tool.name.as_str()), tool);
            if let Some(skill) = plan.skills.iter().find(|skill| skill.path == path) {
                assert_eq!(skill.reason_code, Some(code));
            }
        }
    }

    #[test]
    fn rulesync_personal_destinations_are_portable_and_have_one_owner() {
        let expected = [
            ("claudecode", ".claude/CLAUDE.md", ".claude/skills"),
            ("codexcli", ".codex/AGENTS.md", ".agents/skills"),
            ("geminicli", ".gemini/GEMINI.md", ".gemini/skills"),
            (
                "antigravity-ide",
                ".gemini/config/GEMINI.md",
                ".gemini/config/skills",
            ),
            (
                "copilotcli",
                ".copilot/copilot-instructions.md",
                ".copilot/skills",
            ),
            ("cursor", ".cursor/rules/wenlan.mdc", ".cursor/skills"),
            (
                "opencode",
                ".config/opencode/AGENTS.md",
                ".config/opencode/skills",
            ),
            ("musecode", ".config/muse/AGENTS.md", ".config/muse/skills"),
        ];
        assert_eq!(PERSONAL_TARGETS.len(), expected.len());
        let mut destinations = std::collections::BTreeSet::new();
        for (id, rules, skills) in expected {
            let target = personal_target(id).unwrap();
            for (actual, expected) in [
                (target.rules.destination, rules),
                (target.skills.destination, skills),
            ] {
                let path = Path::new(actual);
                assert!(destinations.insert(plan_path(path).to_ascii_lowercase()));
                assert_eq!(plan_path(path), expected);
                for home in ["/Users/Test User", "/home/test-user", "C:/Users/Test User"] {
                    let home = Path::new(home);
                    assert_eq!(home.join(path), home.join(expected));
                    let resolved = home.join(path);
                    let relative = resolved.strip_prefix(home).unwrap();
                    assert_eq!(plan_path(relative), expected);
                }
            }
        }
        let gemini = personal_target("geminicli").unwrap();
        let windows_relative = plan_path(Path::new(gemini.rules.destination)).replace('/', "\\");
        assert_eq!(
            format!("%USERPROFILE%\\{windows_relative}"),
            r"%USERPROFILE%\.gemini\GEMINI.md"
        );
    }

    #[test]
    fn cursor_mdc_header_is_not_imported_as_rule_text() {
        let home = tempfile::tempdir().unwrap();
        let rules = home.path().join(".cursor/rules/wenlan.mdc");
        std::fs::create_dir_all(rules.parent().unwrap()).unwrap();
        std::fs::write(rules, format!("{CURSOR_RULE_HEADER}Cursor rule body.\n")).unwrap();

        let adoption = discover_adoption(home.path()).unwrap();

        assert_eq!(
            adoption.overlays.get("cursor").map(String::as_str),
            Some("Cursor rule body.\n")
        );
    }

    #[test]
    fn line_changes_include_deletions_and_final_newline_changes() {
        let (added, removed, rendered) = describe_change("AGENTS.md", "a\nb\nc", "a\nc\n");
        assert_eq!((added, removed), (1, 2));
        assert!(rendered.contains("-b\n-c\n\\ No newline at end of file\n+c\n"));
    }

    #[test]
    fn tool_only_deletion_survives_an_unrelated_master_edit() {
        let base = "one\ntwo\nthree\n";
        let local = "one\nthree\n";
        assert_eq!(
            merge_rule_text(base, local, "one\ntwo\nnew\n").unwrap(),
            "one\nnew\n"
        );
        assert!(merge_rule_text(base, local, "one\nsecond\nthree\n").is_err());
    }

    #[test]
    fn rulesync_merge_separates_a_new_line_after_a_removed_final_newline() {
        let merged = merge_rule_text(
            "Shared rule.\n",
            "Shared rule.",
            "Shared rule.\nAdded rule.\n",
        );
        assert_eq!(merged.unwrap(), "Shared rule.\nAdded rule.\n");
    }

    #[test]
    fn promotion_uses_edit_position_to_disambiguate_repeated_rules() {
        assert_eq!(
            promote_changes("cursor", false, "x\nx\n", "", "x\nx\n", "y\nx\n").unwrap(),
            ("y\nx\n".into(), String::new(), false)
        );
        assert_eq!(
            promote_changes("cursor", false, "x\ny\n", "", "x\ny\n", "z\ny\n").unwrap(),
            ("z\ny\n".into(), String::new(), false)
        );
        assert_eq!(
            promote_changes("cursor", false, "x\n", "y\ny\n", "x\ny\ny\n", "x\nz\ny\n").unwrap(),
            ("x\nz\n".into(), "y\n".into(), true)
        );
    }

    #[test]
    fn all_tools_promotion_targets_the_edited_overlay_occurrence() {
        let mut master = PersonalMaster {
            read_when_needed: Default::default(),
            shared: "Repeated rule.\n".into(),
            overlays: BTreeMap::from([("cursor".into(), "Repeated rule.\n".into())]),
            unenrolled_overlays: BTreeSet::new(),
            kept_own_rule_files: BTreeSet::new(),
            claude_imported_rules: None,
            codex_sync_replaced: false,
            skills: Vec::new(),
            overrides: BTreeMap::new(),
        };
        let before = master.authored_rule_text("cursor");

        assert!(master
            .promote_tool_edit("cursor", &before, "Repeated rule.\nEdited tool rule.\n")
            .unwrap());
        assert_eq!(master.shared, "Repeated rule.\nEdited tool rule.\n");
        assert_eq!(master.overlays.get("cursor").unwrap(), "");
    }

    #[test]
    fn promotion_maps_codex_overlay_edits_past_the_managed_header() {
        let mut master = PersonalMaster {
            read_when_needed: Default::default(),
            shared: "Shared rule.\n".into(),
            overlays: BTreeMap::from([("codexcli".into(), "Codex rule.\n".into())]),
            unenrolled_overlays: BTreeSet::new(),
            kept_own_rule_files: BTreeSet::new(),
            claude_imported_rules: None,
            codex_sync_replaced: true,
            skills: Vec::new(),
            overrides: BTreeMap::new(),
        };
        let before = master.authored_rule_text("codexcli");
        let edited = before.replace("Codex rule.", "Edited Codex rule.");

        assert!(master
            .promote_tool_edit("codexcli", &before, &edited)
            .unwrap());
        assert_eq!(master.shared, "Shared rule.\nEdited Codex rule.\n");
        assert_eq!(master.overlays.get("codexcli").unwrap(), "");
    }

    #[test]
    fn promotion_maps_edits_after_an_accepted_local_insertion() {
        let mut master = PersonalMaster {
            read_when_needed: Default::default(),
            shared: "Shared rule.\n".into(),
            overlays: BTreeMap::from([("cursor".into(), "Cursor rule.\n".into())]),
            unenrolled_overlays: BTreeSet::new(),
            kept_own_rule_files: BTreeSet::new(),
            claude_imported_rules: None,
            codex_sync_replaced: false,
            skills: Vec::new(),
            overrides: BTreeMap::new(),
        };
        let base = master.authored_rule_text("cursor");
        let local = "Shared rule.\nAccepted local insertion.\nCursor rule.\n";
        master.overrides.insert(
            "cursor".into(),
            LocalText {
                base,
                edited: local.into(),
            },
        );
        let before = master.rule_text("cursor", &[], Path::new("/home")).unwrap();
        let edited = before.replace("Cursor rule.", "Edited Cursor rule.");

        assert!(master
            .promote_tool_edit("cursor", &before, &edited)
            .unwrap());
        assert_eq!(master.shared, "Shared rule.\nEdited Cursor rule.\n");
        assert_eq!(master.overlays.get("cursor").unwrap(), "");
    }

    #[test]
    fn promotion_keeps_multiple_appended_overlay_edits_in_file_order() {
        let mut master = PersonalMaster {
            read_when_needed: Default::default(),
            shared: "Shared rule.\n".into(),
            overlays: BTreeMap::from([(
                "cursor".into(),
                "First rule.\nMiddle rule.\nLast rule.\n".into(),
            )]),
            unenrolled_overlays: BTreeSet::new(),
            kept_own_rule_files: BTreeSet::new(),
            claude_imported_rules: None,
            codex_sync_replaced: false,
            skills: Vec::new(),
            overrides: BTreeMap::new(),
        };
        let before = master.authored_rule_text("cursor");
        let edited = before
            .replace("First rule.", "Edited first rule.")
            .replace("Last rule.", "Edited last rule.");

        assert!(master
            .promote_tool_edit("cursor", &before, &edited)
            .unwrap());
        assert_eq!(
            master.shared,
            "Shared rule.\nEdited first rule.\nEdited last rule.\n"
        );
        assert_eq!(master.overlays.get("cursor").unwrap(), "Middle rule.\n");
    }

    fn separator_master(shared: &str, overlay: &str) -> PersonalMaster {
        PersonalMaster {
            read_when_needed: Default::default(),
            shared: shared.into(),
            overlays: BTreeMap::from([("cursor".into(), overlay.into())]),
            unenrolled_overlays: BTreeSet::new(),
            kept_own_rule_files: BTreeSet::new(),
            claude_imported_rules: None,
            codex_sync_replaced: false,
            skills: Vec::new(),
            overrides: BTreeMap::new(),
        }
    }

    /// The blank line before a tool's heading is added only when lines were
    /// added to the shared rules; a person's deletion of it stays.
    #[test]
    fn blank_line_before_a_tool_heading_is_added_only_with_added_lines() {
        let mut master = separator_master("A\n", "# Cursor\n- Own.\n");
        let before = master.authored_rule_text("cursor");
        let edited = before.replacen("A\n", "A\n- New.\n", 1);
        master
            .promote_tool_edit("cursor", &before, &edited)
            .unwrap();
        assert_eq!(master.shared, "A\n- New.\n\n");

        // The person deletes the blank line; nothing added, nothing re-added.
        let mut master = separator_master("A\n- New.\n", "# Cursor\n- Own.\n");
        let before = master.authored_rule_text("cursor");
        let again = master.clone();
        master
            .promote_tool_edit("cursor", &before, &before)
            .unwrap();
        assert_eq!(master.shared, again.shared);

        // Editing a shared rule in place adds no blank line.
        let mut master = separator_master("A\nB\n", "# Cursor\n- Own.\n");
        let before = master.authored_rule_text("cursor");
        let edited = before.replacen("A\n", "A2\n", 1);
        master
            .promote_tool_edit("cursor", &before, &edited)
            .unwrap();
        assert_eq!(master.shared, "A2\nB\n");
    }

    #[test]
    fn added_line_joins_the_list_before_trailing_blank_lines() {
        let mut shared = vec!["A\n".to_owned(), "\n".to_owned()];
        add_to_shared(&mut shared, vec!["B\n".to_owned()]);
        assert_eq!(shared.concat(), "A\nB\n\n");
    }

    #[test]
    fn crlf_separators_keep_crlf() {
        let mut master = separator_master("A\r\n", "# Cursor\r\n- Own.\r\n");
        let before = master.authored_rule_text("cursor");
        let edited = before.replacen("A\r\n", "A\r\n- New.\r\n", 1);
        master
            .promote_tool_edit("cursor", &before, &edited)
            .unwrap();
        assert_eq!(master.shared, "A\r\n- New.\r\n\r\n");
        let mut shared = vec!["# H\r\n".to_owned()];
        add_to_shared(&mut shared, vec!["B\r\n".to_owned()]);
        assert_eq!(shared.concat(), "# H\r\n\r\nB\r\n");
    }

    #[test]
    fn promotion_refuses_edits_inside_unmanaged_text_but_keeps_new_additions() {
        assert!(promote_changes(
            "cursor",
            false,
            "Shared rule.\n",
            "",
            "Shared rule.\nGenerated or local text.\n",
            "Shared rule.\nEdited generated or local text.\n",
        )
        .is_err());

        assert_eq!(
            promote_changes(
                "cursor",
                false,
                "Shared rule.\n",
                "",
                "Shared rule.\n## How I work\n- generated rule\n",
                "Shared rule.\n## How I work\n- generated rule\nNew rule\n",
            )
            .unwrap(),
            ("Shared rule.\nNew rule\n".into(), String::new(), true)
        );
        assert_eq!(
            promote_changes(
                "cursor",
                false,
                "",
                "",
                "## How I work\n- generated rule\n",
                "## How I work\n- generated rule\nNew rule\n",
            )
            .unwrap(),
            ("New rule\n".into(), String::new(), true)
        );
    }

    #[test]
    fn shared_masters_refuse_credentials_without_echoing_them() {
        let fixture = ["sk-", &"x".repeat(24)].concat();
        let error = reject_secret_lines(&format!("ordinary rule\nBearer {fixture}")).unwrap_err();
        assert_eq!(error.to_string(), "possible credential on line 2");
        assert!(reject_secret_lines("Read API keys from the system keychain.").is_ok());
        assert!(reject_secret_lines("SERVICE_TOKEN=w79wxza928af410e9c4f36xdpycb01h6").is_err());
    }
}
