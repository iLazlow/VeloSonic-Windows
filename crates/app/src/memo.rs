//! Derived view data, rebuilt only when the revision changes.
//!
//! `view` runs several times a second during playback, so it must not filter or sort the
//! library each time.
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Revision the entries belong to, and the entries.
type Entries = (u64, HashMap<String, Rc<dyn Any>>);

#[derive(Default)]
pub struct Memo {
    entries: RefCell<Entries>,
}

impl Memo {
    pub fn get<T: 'static>(&self, revision: u64, key: &str, make: impl FnOnce() -> T) -> Rc<T> {
        {
            let mut entries = self.entries.borrow_mut();
            if entries.0 != revision {
                *entries = (revision, HashMap::new());
            }
            if let Some(hit) = entries.1.get(key)
                && let Ok(hit) = hit.clone().downcast::<T>()
            {
                return hit;
            }
        }
        // Not borrowed while computing, so `make` may use the memo itself.
        let value = Rc::new(make());
        self.entries
            .borrow_mut()
            .1
            .insert(key.to_string(), value.clone());
        value
    }
}
