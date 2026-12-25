//! Questions of an agent to the user, and the prompt with the answers.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::ids::QuestionId;

pub const QUESTION_LIMIT: usize = 3;
pub const OPTION_LIMIT: usize = 4;
const ANSWER_HEADER: &str = "Clanker user response to your pending question.\n";
const DISMISSED: &str = "The user dismissed the question without answering.\n";
const DISMISSED_AWAY: &str = "The question was cancelled because the agent is away.\n";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionItem {
    pub text: String,
    /// At most `OPTION_LIMIT` options.
    pub options: Vec<String>,
    pub allow_multiple: bool,
    pub allow_freeform: bool,
}

/// An open question. The agent waits for the answers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub id: QuestionId,
    /// One to `QUESTION_LIMIT` items.
    pub items: Vec<QuestionItem>,
}

/// The answer to one item.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// Indexes of the selected options.
    pub choices: Vec<usize>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum AnswerError {
    #[error("Answer each question before submitting.")]
    Incomplete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DismissReason {
    User,
    /// The agent went away.
    Away,
}

impl Question {
    /// True if the user can submit these answers.
    pub fn is_answered(&self, answers: &[Answer]) -> bool {
        self.answer_prompt(answers).is_ok()
    }

    /// The prompt that gives the answers to the agent.
    pub fn answer_prompt(&self, answers: &[Answer]) -> Result<String, AnswerError> {
        if answers.len() != self.items.len() {
            return Err(AnswerError::Incomplete);
        }
        let mut prompt = String::from(ANSWER_HEADER);
        for (item, answer) in self.items.iter().zip(answers) {
            let text = answer.text.trim();
            let known = answer
                .choices
                .iter()
                .all(|choice| *choice < item.options.len());
            let repeated =
                (1..answer.choices.len()).any(|i| answer.choices[..i].contains(&answer.choices[i]));
            if !known
                || repeated
                || (!item.allow_multiple && answer.choices.len() > 1)
                || (!item.allow_freeform && !text.is_empty())
                || (answer.choices.is_empty() && text.is_empty())
            {
                return Err(AnswerError::Incomplete);
            }
            prompt.push_str("\nQuestion: ");
            prompt.push_str(&item.text);
            for (_, option) in item
                .options
                .iter()
                .enumerate()
                .filter(|(i, _)| answer.choices.contains(i))
            {
                prompt.push_str("\nSelected: ");
                prompt.push_str(option);
            }
            if !text.is_empty() {
                prompt.push_str("\nTyped answer: ");
                prompt.push_str(text);
            }
        }
        Ok(prompt)
    }

    /// The prompt after the user dismissed the question, or the agent went away.
    pub fn dismiss_prompt(&self, reason: DismissReason) -> String {
        let mut prompt = String::from(ANSWER_HEADER);
        prompt.push_str(match reason {
            DismissReason::User => DISMISSED,
            DismissReason::Away => DISMISSED_AWAY,
        });
        for item in &self.items {
            prompt.push_str("\nQuestion: ");
            prompt.push_str(&item.text);
        }
        prompt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question() -> Question {
        let options = vec!["Red".to_owned(), "Blue".to_owned()];
        Question {
            id: QuestionId::FIRST,
            items: vec![
                QuestionItem {
                    text: "Color?".into(),
                    options: options.clone(),
                    allow_multiple: true,
                    allow_freeform: false,
                },
                QuestionItem {
                    text: "Why?".into(),
                    options,
                    allow_multiple: false,
                    allow_freeform: true,
                },
            ],
        }
    }

    fn answer(choices: &[usize], text: &str) -> Answer {
        Answer {
            choices: choices.to_vec(),
            text: text.into(),
        }
    }

    #[test]
    fn answers_become_a_prompt_in_option_order() {
        let prompt = question()
            .answer_prompt(&[answer(&[1, 0], ""), answer(&[], " Because ")])
            .unwrap();
        assert_eq!(
            prompt,
            "Clanker user response to your pending question.\n\nQuestion: Color?\nSelected: Red\nSelected: Blue\n\
             Question: Why?\nTyped answer: Because"
        );
    }

    #[test]
    fn incomplete_answers_are_refused() {
        let good = answer(&[0], "");
        for (first, second) in [
            (answer(&[], ""), good.clone()),
            (answer(&[], "text"), good.clone()),
            (answer(&[2], ""), good.clone()),
            (answer(&[0, 0], ""), good.clone()),
            (good.clone(), answer(&[0, 1], "")),
            (good.clone(), answer(&[], "  ")),
        ] {
            assert!(!question().is_answered(&[first, second]));
        }
        assert!(!question().is_answered(std::slice::from_ref(&good)));
        assert!(question().is_answered(&[good.clone(), good]));
    }

    #[test]
    fn a_dismissal_names_the_questions() {
        assert_eq!(
            question().dismiss_prompt(DismissReason::User),
            "Clanker user response to your pending question.\nThe user dismissed the question without answering.\n\
             \nQuestion: Color?\nQuestion: Why?"
        );
    }
}
