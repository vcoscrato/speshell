//! What several parts' UI shares: the Theme and Icons globals and the shared components
//! (in their .slint files), and the icons behind Icons.
pub mod icons;

use slint::{Model, VecModel};

/// Keep delegates, their animations and what is held in them when only a few rows change, come or go.
pub fn sync_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let (old, new) = (model.row_count(), rows.len());
    let same = |at: usize, row: &T| model.row_data(at).as_ref() == Some(row);
    let head = rows.iter().enumerate().take_while(|(i, row)| same(*i, row)).count();
    let tail = rows[head..].iter().rev().zip((head..old).rev()).take_while(|(row, at)| same(*at, row)).count();
    if old != new && head + tail == 0 {
        return model.set_vec(rows);
    }
    for (i, row) in rows.into_iter().enumerate().take(new - tail).skip(head) {
        if i >= old - tail {
            model.insert(i, row);
        } else if !same(i, &row) {
            model.set_row_data(i, row);
        }
    }
    for _ in new..old {
        model.remove(new - tail);
    }
}
