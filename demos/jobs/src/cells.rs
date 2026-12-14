use fore::cells::Cell;
use fore::twin::TwinError;
pub fn jobs() -> Result<Vec<Cell>, TwinError> {
    let mut cells = fore_figure8::cells::demo()?;
    for cell in &mut cells {
        cell.w = cell.w.max(10.4);
        cell.d = cell.d.max(4.);
    }
    Ok(cells)
}
