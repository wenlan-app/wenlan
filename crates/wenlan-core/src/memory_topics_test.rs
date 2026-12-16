// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::llm_provider::{LlmBackend, LlmError, LlmRequest};

/// Answers by the question's label and counts what it was asked.
struct Sorter<F: Fn(&str, &str) -> Option<String> + Send + Sync> {
    answer: F,
    asked: std::sync::Mutex<Vec<String>>,
}

fn sorter<F: Fn(&str, &str) -> Option<String> + Send + Sync>(answer: F) -> Sorter<F> {
    Sorter {
        answer,
        asked: Default::default(),
    }
}

#[async_trait::async_trait]
impl<F: Fn(&str, &str) -> Option<String> + Send + Sync> LlmProvider for Sorter<F> {
    async fn generate(&self, request: LlmRequest) -> Result<String, LlmError> {
        let label = request.label.unwrap_or_default();
        self.asked.lock().unwrap().push(label.clone());
        (self.answer)(&label, &request.user_prompt)
            .ok_or_else(|| LlmError::InferenceFailed("down".into()))
    }
    fn is_available(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "sorter"
    }
    fn backend(&self) -> LlmBackend {
        LlmBackend::Api
    }
}

fn memories(count: usize) -> Vec<TopicMemory> {
    (0..count)
        .map(|i| TopicMemory {
            id: format!("mem_{i}"),
            text: format!("Fact {i}"),
            file: None,
        })
        .collect()
}

const LIST: &str = r#"Here: [{"name":"Watering","holds":"pumps"},{"name":" Seed  beds "},{"name":"watering"},{"name":"Not filed yet"}]"#;

#[tokio::test]
async fn ux_mem_12_only_known_memories_and_listed_topics_are_used() {
    let model = sorter(|label, _| {
        Some(match label {
            "memory_topics_list" => LIST.into(),
            // 99 is no memory, topic 7 is not in the list, 4 is left out.
            _ => r#"{"1":1,"2":"2","3":7,"99":1}"#.into(),
        })
    });
    let homes = sort_project(&model, &memories(4), &|_| {}).await.unwrap();
    let home = |id: &str| homes[id].as_deref();
    assert_eq!(homes.len(), 4);
    assert_eq!(home("mem_0"), Some("Watering"));
    assert_eq!(home("mem_1"), Some("Seed beds"));
    assert_eq!(home("mem_2"), None);
    assert_eq!(home("mem_3"), None);
}

#[tokio::test]
async fn ux_mem_12_a_failed_call_decides_nothing() {
    let down = sorter(|label, _| (label == "memory_topics_list").then(|| LIST.into()));
    assert!(sort_project(&down, &memories(3), &|_| {}).await.is_none());
    assert_eq!(
        down.asked.lock().unwrap().len(),
        3,
        "each question is asked at most twice"
    );
    let files_nothing = sorter(|label, _| {
        Some(match label {
            "memory_topics_list" => LIST.into(),
            _ => r#"{"1":0,"2":0,"3":0}"#.into(),
        })
    });
    assert!(sort_project(&files_nothing, &memories(3), &|_| {})
        .await
        .is_none());
    let nonsense = sorter(|_, _| Some("I cannot do that.".into()));
    assert!(sort_project(&nonsense, &memories(3), &|_| {})
        .await
        .is_none());
}

#[tokio::test]
async fn ux_mem_12_a_topic_too_large_for_the_project_is_split_once() {
    let model = sorter(|label, prompt| {
        Some(match label {
            "memory_topics_list" => LIST.into(),
            "memory_topics_split" => {
                r#"[{"name":"Pumps"},{"name":"Seed beds"},{"name":"Hoses"}]"#.into()
            }
            _ => {
                // All but each batch's last in topic 1, then split in two.
                let split = prompt.contains("2: Hoses");
                let second = |n| if split { n % 2 == 1 } else { n == BATCH };
                let picks: Vec<String> = (1..=BATCH)
                    .map(|n| format!("\"{n}\":{}", 1 + usize::from(second(n))))
                    .collect();
                format!("{{{}}}", picks.join(","))
            }
        })
    });
    let read = std::sync::Mutex::new(Vec::new());
    let homes = sort_project(&model, &memories(160), &|done| {
        read.lock().unwrap().push(done)
    })
    .await
    .unwrap();
    let count = |name: &str| {
        homes
            .values()
            .filter(|home| home.as_deref() == Some(name))
            .count()
    };
    let sizes = ["Pumps", "Hoses", "Seed beds", "Watering"].map(count);
    assert_eq!(sizes, [79, 79, 2, 0]);
    assert_eq!(*read.lock().unwrap(), [80, 160]);
    assert_eq!(model.asked.lock().unwrap().len(), 6);
}

#[tokio::test]
async fn ux_mem_12_a_split_that_files_nothing_leaves_the_topic_whole() {
    let model = sorter(|label, prompt| {
        Some(match label {
            "memory_topics_list" => LIST.into(),
            "memory_topics_split" => r#"[{"name":"Pumps"},{"name":"Hoses"}]"#.into(),
            _ => {
                let topic = u8::from(!prompt.contains("2: Hoses"));
                let picks: Vec<String> = (1..=BATCH).map(|n| format!("\"{n}\":{topic}")).collect();
                format!("{{{}}}", picks.join(","))
            }
        })
    });
    let homes = sort_project(&model, &memories(160), &|_| {}).await.unwrap();
    assert!(homes
        .values()
        .all(|home| home.as_deref() == Some("Watering")));
}

#[test]
fn held_and_secret_memories_are_never_shown_to_the_model() {
    assert!(may_read(false, "The pump runs at dawn"));
    assert!(!may_read(true, "The pump runs at dawn"));
    assert!(!may_read(false, "mail jo@example.com about the pump"));
}

/// A topic's name is printed in a terminal, so one that could steer it is dropped.
#[test]
fn ux_mem_12_a_topic_name_with_control_characters_is_dropped() {
    let answer = r#"[{"name":"Beds\u001b[2J"},{"name":"Water\u202eing"},{"name":"Seeds"}]"#;
    let names: Vec<String> = read_topics(answer, 15, &[])
        .unwrap()
        .into_iter()
        .map(|topic| topic.name)
        .collect();
    assert_eq!(names, ["Seeds"]);
}

/// An answer that skips most of the batch is asked again, not stored.
#[test]
fn ux_mem_12_an_answer_that_skips_most_memories_is_not_used() {
    let memories: Vec<TopicMemory> = (0..4)
        .map(|n| TopicMemory {
            id: format!("m{n}"),
            text: "x".into(),
            file: None,
        })
        .collect();
    let batch: Vec<&TopicMemory> = memories.iter().collect();
    let topics = [Topic {
        name: "Seeds".into(),
        holds: String::new(),
    }];
    assert!(read_homes(r#"{"1":1}"#, &topics, &batch).is_none());
    let homes = read_homes(r#"{"1":1,"2":1}"#, &topics, &batch).unwrap();
    assert_eq!(homes["m0"].as_deref(), Some("Seeds"));
    assert_eq!(homes["m3"], None);
}
