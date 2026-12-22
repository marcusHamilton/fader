//! The two boxes you can type in: a group's name, and the Discord
//! Application ID in Settings. Each knows what it takes and what saving it
//! changes.

use crate::core::edit::Edit;

/// How long a group name can be, in characters.
const MAX_NAME: usize = 32;
/// Discord's ids are 17 to 20 digits; a little room past that.
const MAX_APP_ID: usize = 25;

#[derive(Debug, Clone, PartialEq)]
enum Field {
    /// The name of the group at this index.
    GroupName(usize),
    AppId,
}

/// A box being typed in: what it holds now and what it showed first.
#[derive(Debug, Clone, PartialEq)]
pub struct TextField {
    field: Field,
    pub text: String,
    shown: String,
}

impl TextField {
    pub fn group_name(group: usize, name: &str) -> TextField {
        TextField::new(Field::GroupName(group), name)
    }

    pub fn app_id(shown: &str) -> TextField {
        TextField::new(Field::AppId, shown)
    }

    fn new(field: Field, shown: &str) -> TextField {
        TextField {
            field,
            text: shown.to_string(),
            shown: shown.to_string(),
        }
    }

    pub fn is_name(&self) -> bool {
        matches!(self.field, Field::GroupName(_))
    }

    /// Whether the text differs from what the box first showed.
    pub fn changed(&self) -> bool {
        self.text != self.shown
    }

    /// Adds a typed character if the box takes it. A name takes anything
    /// printable but `;`, which settings files use between keys; an ID
    /// takes digits only.
    pub fn type_char(&mut self, c: char) -> bool {
        let fits = match self.field {
            Field::GroupName(_) => {
                !c.is_control() && c != ';' && self.text.chars().count() < MAX_NAME
            }
            Field::AppId => c.is_ascii_digit() && self.text.len() < MAX_APP_ID,
        };
        if fits {
            self.text.push(c);
        }
        fits
    }

    /// Whether Ctrl+V pastes here.
    pub fn takes_paste(&self) -> bool {
        self.field == Field::AppId
    }

    /// Adds pasted text. An ID keeps only the digits, so a pasted line with
    /// a label or spaces still works.
    pub fn paste(&mut self, text: &str) -> bool {
        if !self.takes_paste() {
            return false;
        }
        self.text.extend(text.chars().filter(char::is_ascii_digit));
        self.text.truncate(MAX_APP_ID);
        true
    }

    /// The settings change that saving the box makes.
    pub fn edit(self) -> Edit {
        match self.field {
            Field::GroupName(g) => Edit::Rename(g, self.text),
            Field::AppId => Edit::SetDiscordApp(self.text),
        }
    }
}
