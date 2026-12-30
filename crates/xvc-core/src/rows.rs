use std::ops::Range;
use std::rc::Rc;

use floem::prelude::*;

/// The items of a long list, of which only those in view get views.
pub struct Rows<T>(pub Rc<Vec<T>>);

impl<T: Clone> VirtualVector<T> for Rows<T> {
    fn total_len(&self) -> usize {
        self.0.len()
    }

    fn slice(&self, range: Range<usize>) -> impl Iterator<Item = T> {
        self.0[range].iter().cloned()
    }
}
