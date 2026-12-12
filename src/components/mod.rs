//! What several parts' UI shares: the Theme and Icons globals and the shared components
//! (in their .slint files), and the icons behind Icons.
pub mod icons;

use slint::{Model, VecModel};

/// Keep delegates and their animations alive when only a few rows change.
pub fn sync_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    if model.row_count() != rows.len() {
        return model.set_vec(rows);
    }
    for (i, row) in rows.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
}
