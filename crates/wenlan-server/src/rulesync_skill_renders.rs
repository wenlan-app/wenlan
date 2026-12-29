// SPDX-License-Identifier: Apache-2.0
//! The renders behind one waiting skill's card. A card shows what accepting
//! it changes in every AI tool, so its skill is rendered for each of them.
//! Each renderer run starts a program, and a page checks many cards at once,
//! so one run renders the skill for all the tools that read the same source.

use std::cell::RefCell;

use anyhow::Result;
use wenlan_core::rulesync_personal::PERSONAL_TARGETS;
use wenlan_core::rulesync_renderer::RenderTooSlow;
use wenlan_core::rulesync_skill::SkillFiles;

use crate::rulesync_routes::SkillPackages;

/// `run` renders skills for the named renderers in one go.
pub(crate) struct CardRenders<R> {
    run: R,
    /// Each source rendered so far, with every tool's files, or `None` when
    /// the one run for all tools failed and each tool gets its own.
    made: RefCell<Vec<(SkillPackages, Option<SkillFiles>)>>,
}

impl<R: Fn(&[&str], &SkillPackages) -> Result<SkillFiles>> CardRenders<R> {
    pub(crate) fn new(run: R) -> Self {
        Self {
            run,
            made: RefCell::default(),
        }
    }

    /// `skills` rendered for `renderer`. The answer may also hold the other
    /// tools' files, each under its own tool's folder.
    pub(crate) fn render(&self, renderer: &str, skills: &SkillPackages) -> Result<SkillFiles> {
        let known = self
            .made
            .borrow()
            .iter()
            .find(|(source, _)| source == skills)
            .map(|(_, files)| files.clone());
        let together = match known {
            Some(files) => files,
            None => {
                let files = match (self.run)(&all_renderers(), skills) {
                    Ok(files) => Some(files),
                    // Trying again per tool would wait as long for each.
                    Err(error) if error.is::<RenderTooSlow>() => return Err(error),
                    // One tool's trouble with it stays that tool's.
                    Err(_) => None,
                };
                self.made.borrow_mut().push((skills.clone(), files.clone()));
                files
            }
        };
        match together {
            Some(files) => Ok(files),
            None => (self.run)(&[renderer], skills),
        }
    }
}

/// Every tool's skill renderer, each once.
pub(crate) fn all_renderers() -> Vec<&'static str> {
    let mut renderers: Vec<_> = PERSONAL_TARGETS
        .iter()
        .map(|target| target.skills.renderer)
        .collect();
    renderers.sort_unstable();
    renderers.dedup();
    renderers
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use wenlan_core::rulesync_renderer::SkillRejected;

    fn skill(text: &str) -> SkillPackages {
        [(
            "demo".to_owned(),
            [(PathBuf::from("SKILL.md"), text.as_bytes().to_vec())].into(),
        )]
        .into()
    }

    fn stand_in(renderers: &[&str]) -> SkillFiles {
        renderers
            .iter()
            .map(|name| (Path::new(name).join("SKILL.md"), name.as_bytes().to_vec()))
            .collect()
    }

    /// UX-SKILL-42: a card checks what it changes in every tool with one run,
    /// and with one more for each different source only.
    #[test]
    fn ux_skill_42_a_card_renders_one_source_once_for_all_tools() {
        let runs = RefCell::new(0);
        let renders = CardRenders::new(|renderers: &[&str], _: &SkillPackages| {
            *runs.borrow_mut() += 1;
            Ok(stand_in(renderers))
        });
        for target in PERSONAL_TARGETS {
            let renderer = target.skills.renderer;
            let files = renders.render(renderer, &skill("same")).unwrap();
            assert_eq!(
                files[&Path::new(renderer).join("SKILL.md")],
                renderer.as_bytes()
            );
        }
        assert_eq!(*runs.borrow(), 1);
        renders.render("cursor", &skill("another")).unwrap();
        assert_eq!(*runs.borrow(), 2);
    }

    /// A skill one tool's renderer refuses still goes to the others, and is
    /// tried for all tools at once only the first time.
    #[test]
    fn ux_skill_42_a_card_one_tool_refuses_is_rendered_tool_by_tool() {
        let together = RefCell::new(0);
        let renders = CardRenders::new(|renderers: &[&str], _: &SkillPackages| {
            if renderers.len() > 1 {
                *together.borrow_mut() += 1;
            }
            if renderers.contains(&"cursor") {
                return Err(SkillRejected.into());
            }
            Ok(stand_in(renderers))
        });
        let source = skill("odd");
        let claude = renders.render("claudecode", &source).unwrap();
        assert_eq!(claude, stand_in(&["claudecode"]));
        assert!(renders
            .render("cursor", &source)
            .unwrap_err()
            .is::<SkillRejected>());
        assert_eq!(*together.borrow(), 1);
    }

    /// A renderer that never finishes is waited for once, not once per tool.
    #[test]
    fn a_render_that_took_too_long_is_not_tried_again_per_tool() {
        let runs = RefCell::new(0);
        let renders = CardRenders::new(|_: &[&str], _: &SkillPackages| {
            *runs.borrow_mut() += 1;
            Err(RenderTooSlow.into())
        });
        let error = renders.render("cursor", &skill("slow")).unwrap_err();
        assert!(error.is::<RenderTooSlow>());
        assert_eq!(*runs.borrow(), 1);
    }
}
