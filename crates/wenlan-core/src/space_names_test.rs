// SPDX-License-Identifier: Apache-2.0
use super::*;

/// An empty whole library with the folder `pages/Recipes` in it.
fn library() -> tempfile::TempDir {
    let library = tempfile::tempdir().unwrap();
    let hidden = library.path().join(".wenlan");
    std::fs::create_dir_all(&hidden).unwrap();
    std::fs::create_dir_all(library.path().join("pages/Recipes")).unwrap();
    std::fs::write(hidden.join(crate::export::knowledge::LAYOUT_FILE), "{}").unwrap();
    library
}

#[test]
fn ux_anywhere_25_a_space_keeps_the_folder_it_was_given() {
    let library = library();
    let root = library.path();
    assert_eq!(give(root, "plan").unwrap(), "plan");
    // It would come first in any sorted list, and is the same folder on a Mac.
    assert_eq!(give(root, "Plan").unwrap(), "Plan 2");
    assert_eq!(give(root, "plan").unwrap(), "plan");
    assert_eq!(folder_of(root, "Plan").unwrap(), "Plan 2");
    // Names a disk keeps for itself, and a folder the person made in `pages`.
    assert_eq!(give(root, "CON.txt").unwrap(), "CON (Space).txt");
    assert_eq!(give(root, "Recipes").unwrap(), "Recipes 2");
    // Only asked for: nothing is given out.
    assert_eq!(folder_of(root, "Trips").unwrap(), "Trips");
    assert!(!read(root).unwrap().spaces.contains_key("Trips"));
}

#[test]
fn ux_anywhere_25_a_renamed_space_gets_a_folder_of_its_new_name() {
    let library = library();
    let root = library.path();
    give(root, "Trips").unwrap();
    give(root, "Home").unwrap();
    rename(root, "Trips", "home").unwrap();
    assert_eq!(folder_of(root, "home").unwrap(), "home 2");
    assert_eq!(folder_of(root, "Trips").unwrap(), "Trips");
    forget(root, "Trips").unwrap();
    // Only its capitals change: the folder stays.
    rename(root, "Home", "HOME").unwrap();
    assert_eq!(folder_of(root, "HOME").unwrap(), "Home");
}

#[test]
fn ux_anywhere_25_what_is_left_of_a_deleted_space_is_taken_over_by_none() {
    let library = library();
    let root = library.path();
    give(root, "Work").unwrap();
    give(root, "Gone").unwrap();
    std::fs::create_dir_all(root.join("spaces/Work/skills/kept")).unwrap();
    let layout = BTreeMap::from([("Acme plan".to_string(), "Acme/Acme plan".to_string())]);
    let teams = BTreeMap::from([("Acme plan".to_string(), Some("Acme".to_string()))]);
    note(root, &layout, &teams).unwrap();
    assert_eq!(give(root, "work").unwrap(), "work 2");
    assert_eq!(give(root, "gone").unwrap(), "gone");
    assert_eq!(give(root, "acme").unwrap(), "acme 2");
}

#[test]
fn ux_anywhere_25_a_list_that_cannot_be_read_gives_out_nothing() {
    let library = library();
    let root = library.path();
    for text in ["{", r#"{"format": 2, "spaces": {"Plan": "Plan"}}"#] {
        std::fs::write(file(root), text).unwrap();
        assert!(give(root, "plan").is_err());
        assert!(folder_of(root, "plan").is_err());
        assert_eq!(std::fs::read_to_string(file(root)).unwrap(), text);
    }
}

#[test]
fn a_library_from_before_goes_by_the_name_alone() {
    let root = tempfile::tempdir().unwrap();
    for space in ["Plan", "plan"] {
        assert_eq!(give(root.path(), space).unwrap(), space);
    }
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
}
