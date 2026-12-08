//! RGSS `Table`: a 1-3 dimensional array of `i16` (map data, flags,
//! priorities), as `etc/table.cpp` had it, with reads made safe.

/// A table of `x * y * z` values, x varying fastest.
#[derive(Debug, Clone, Default)]
pub struct Table {
    x: usize,
    y: usize,
    z: usize,
    values: Vec<i16>,
    /// Bumped by every write that lands inside the table: a tilemap reading
    /// this table lays its tiles out again when it changes. This replaces the
    /// C++ `Table::modified` signal, which fired on the same writes (and,
    /// like it, not on a resize).
    revision: u64,
}

/// Equal sizes and values; the revision is bookkeeping, not content.
impl PartialEq for Table {
    fn eq(&self, other: &Self) -> bool {
        (self.x, self.y, self.z) == (other.x, other.y, other.z) && self.values == other.values
    }
}

impl Eq for Table {}

/// A size as the engine gives it: negative counts as zero.
fn extent(n: i32) -> usize {
    n.max(0) as usize
}

impl Table {
    /// A table of zeros.
    pub fn new(x: i32, y: i32, z: i32) -> Self {
        let (x, y, z) = (extent(x), extent(y), extent(z));
        Self {
            x,
            y,
            z,
            values: vec![0; x * y * z],
            revision: 0,
        }
    }

    /// The x, y, z sizes.
    pub fn size(&self) -> [i32; 3] {
        [self.x, self.y, self.z].map(|n| n as i32)
    }

    fn index(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let inside = |v: i32, n: usize| usize::try_from(v).ok().filter(|&v| v < n);
        let (x, y, z) = (inside(x, self.x)?, inside(y, self.y)?, inside(z, self.z)?);
        Some(x + self.x * (y + self.y * z))
    }

    /// The value at x, y, z; 0 outside the table (the C++ read past its end).
    pub fn get(&self, x: i32, y: i32, z: i32) -> i16 {
        self.index(x, y, z).map_or(0, |i| self.values[i])
    }

    /// Stores value at x, y, z. Returns whether it was inside the table
    /// (outside, nothing changes, as in RGSS).
    pub fn set(&mut self, value: i16, x: i32, y: i32, z: i32) -> bool {
        match self.index(x, y, z) {
            Some(i) => {
                self.values[i] = value;
                self.revision = self.revision.wrapping_add(1);
                true
            }
            None => false,
        }
    }

    /// New sizes, keeping the values that still fit at their coordinates.
    pub fn resize(&mut self, x: i32, y: i32, z: i32) {
        let (nx, ny, nz) = (extent(x), extent(y), extent(z));
        if (nx, ny, nz) == (self.x, self.y, self.z) {
            return;
        }
        let mut values = vec![0; nx * ny * nz];
        for k in 0..nz.min(self.z) {
            for j in 0..ny.min(self.y) {
                for i in 0..nx.min(self.x) {
                    values[i + nx * (j + ny * k)] = self.values[i + self.x * (j + self.y * k)];
                }
            }
        }
        *self = Self {
            x: nx,
            y: ny,
            z: nz,
            values,
            revision: self.revision,
        };
    }

    /// `table = other` without moving the box: the sizes and values of
    /// `other`, and a revision step so a tilemap reading this table lays its
    /// tiles out again. `Table#initialize_copy` on a table the engine points
    /// at (a tilemap's `map_data`) goes through here, because replacing the
    /// box would leave the engine with a dangling pointer; the two tables
    /// share nothing afterwards. The caller clones a receiver it may assign to
    /// itself (the values are read before this write).
    pub fn assign(&mut self, other: Self) {
        let revision = self.revision.wrapping_add(1);
        *self = other;
        self.revision = revision;
    }

    /// Every value, x fastest, then y, then z.
    pub fn values(&self) -> &[i16] {
        &self.values
    }

    /// Every value, writable. Not counted as a write: its one user fills a
    /// fresh table (Marshal load), and the C++ wrote that through memcpy
    /// without a notification; Marshal dump reaches the values here too.
    pub fn values_mut(&mut self) -> &mut [i16] {
        &mut self.values
    }

    /// See the field: changes whenever a write landed inside the table.
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

/// What a tilemap last saw of a table it reads by handle: the handle and the
/// table's revision then. A different handle or revision means the tiles have
/// to be laid out again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    handle: usize,
    revision: u64,
}

impl Seen {
    /// Records `ptr`'s current state and says whether it differs from the
    /// last one recorded.
    ///
    /// # Safety
    /// `ptr` is null or a live handle the host's table objects (`crate::Table`)
    pub unsafe fn update(&mut self, ptr: *const Table) -> bool {
        let now = Seen {
            handle: ptr as usize,
            // SAFETY: as documented.
            revision: if ptr.is_null() {
                0
            } else {
                unsafe { &*ptr }.revision
            },
        };
        let changed = now != *self;
        *self = now;
        changed
    }
}

/// A read-only view of a table the engine holds by handle
/// (`crate::Table`): what the tilemap needs, without owning the table.
#[derive(Debug, Clone, Copy)]
pub struct TableView<'a> {
    x: usize,
    y: usize,
    z: usize,
    values: &'a [i16],
}

impl Table {
    /// Reads the table behind a handle, or `None` for no handle.
    ///
    /// # Safety
    /// `ptr` is null or a live handle the host's table objects, and nothing
    /// writes to the table while the view is alive.
    pub unsafe fn view<'a>(ptr: *const Table) -> Option<TableView<'a>> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: as documented.
        let table = unsafe { &*ptr };
        Some(TableView {
            x: table.x,
            y: table.y,
            z: table.z,
            values: &table.values,
        })
    }
}

impl TableView<'_> {
    /// The x, y, z sizes.
    pub fn size(&self) -> [i32; 3] {
        [self.x, self.y, self.z].map(|n| n as i32)
    }

    /// The value at x, y, z; 0 outside the table.
    pub fn get(&self, x: i32, y: i32, z: i32) -> i16 {
        let inside = |v: i32, n: usize| usize::try_from(v).ok().filter(|&v| v < n);
        let (x, y, z) = match (inside(x, self.x), inside(y, self.y), inside(z, self.z)) {
            (Some(x), Some(y), Some(z)) => (x, y, z),
            _ => return 0,
        };
        self.values[x + self.x * (y + self.y * z)]
    }

    /// The value at x, y, z with x and y wrapped into the table (a tilemap
    /// reads past its edges that way).
    pub fn get_wrapped(&self, x: i32, y: i32, z: i32) -> i16 {
        let wrap = |v: i32, n: usize| {
            if n == 0 {
                return 0;
            }
            let n = n as i32;
            let wrapped = v % n;
            if wrapped < 0 { wrapped + n } else { wrapped }
        };
        self.get(wrap(x, self.x), wrap(y, self.y), z)
    }

    /// The value at a flat index, x fastest (`Table#at`); 0 outside.
    pub fn at(&self, index: i32) -> i16 {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.values.get(index))
            .copied()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_in_x_fastest_order() {
        let mut t = Table::new(3, 2, 2);
        assert!(t.set(7, 2, 1, 1));
        assert_eq!(t.get(2, 1, 1), 7);
        assert_eq!(t.values()[2 + 3 * (1 + 2)], 7);
    }

    #[test]
    fn outside_reads_zero_and_writes_nothing() {
        let mut t = Table::new(2, 2, 1);
        assert!(!t.set(5, 2, 0, 0));
        assert!(!t.set(5, -1, 0, 0));
        assert_eq!(t.get(0, 0, 3), 0);
        assert_eq!(t.get(-1, 0, 0), 0);
        assert!(t.values().iter().all(|&v| v == 0));
    }

    #[test]
    fn resize_keeps_what_fits() {
        let mut t = Table::new(3, 3, 1);
        t.set(1, 0, 0, 0);
        t.set(2, 2, 2, 0);
        t.set(3, 1, 1, 0);
        t.resize(2, 2, 2);
        assert_eq!(t.size(), [2, 2, 2]);
        assert_eq!(t.get(0, 0, 0), 1);
        assert_eq!(t.get(1, 1, 0), 3);
        assert_eq!(t.get(1, 1, 1), 0);
    }

    #[test]
    fn negative_sizes_are_empty() {
        let t = Table::new(-4, 2, 1);
        assert_eq!(t.size(), [0, 2, 1]);
        assert!(t.values().is_empty());
    }
}

#[cfg(test)]
mod view_tests {
    use super::*;

    #[test]
    fn a_view_reads_the_table_it_points_at() {
        let mut table = Table::new(4, 3, 2);
        table.set(9, 1, 2, 1);
        // SAFETY: the table outlives the view and nothing writes meanwhile.
        let view = unsafe { Table::view(&table) }.unwrap();
        assert_eq!(view.size(), [4, 3, 2]);
        assert_eq!(view.get(1, 2, 1), 9);
        assert_eq!(view.get(9, 9, 9), 0);
        assert_eq!(view.at(1 + 4 * (2 + 3)), 9);
    }

    #[test]
    fn a_null_handle_is_no_view() {
        assert!(unsafe { Table::view(std::ptr::null()) }.is_none());
    }

    #[test]
    fn wrapped_reads_go_round_the_edges() {
        let mut table = Table::new(3, 2, 1);
        table.set(5, 0, 1, 0);
        // SAFETY: as above.
        let view = unsafe { Table::view(&table) }.unwrap();
        assert_eq!(view.get_wrapped(-3, -1, 0), 5);
        assert_eq!(view.get_wrapped(3, 3, 0), 5);
        let empty = Table::new(0, 0, 0);
        // SAFETY: as above.
        let view = unsafe { Table::view(&empty) }.unwrap();
        assert_eq!(view.get_wrapped(1, 1, 0), 0);
    }
}

#[cfg(test)]
mod revision_tests {
    use super::*;

    #[test]
    fn writes_inside_move_the_revision_and_others_do_not() {
        let mut t = Table::new(2, 2, 1);
        let r0 = t.revision();
        assert!(!t.set(5, 9, 9, 0));
        assert_eq!(t.revision(), r0, "a write outside changes nothing");
        assert!(t.set(5, 1, 1, 0));
        assert_ne!(t.revision(), r0);
        let r1 = t.revision();
        t.resize(3, 3, 1);
        assert_eq!(t.revision(), r1, "Table::modified did not fire on resize");
        let _ = t.values_mut();
        assert_eq!(t.revision(), r1);
    }

    #[test]
    fn equality_ignores_the_revision() {
        let mut a = Table::new(1, 1, 1);
        let b = Table::new(1, 1, 1);
        a.set(0, 0, 0, 0);
        assert_eq!(a, b);
    }

    #[test]
    fn an_assignment_copies_the_content_and_moves_the_revision() {
        let mut receiver = Table::new(1, 1, 1);
        let mut source = Table::new(2, 1, 1);
        source.set(5, 1, 0, 0);
        let before = receiver.revision();
        receiver.assign(source.clone());
        assert_eq!(receiver.size(), [2, 1, 1]);
        assert_eq!(receiver.get(1, 0, 0), 5);
        assert_ne!(receiver.revision(), before, "a tilemap has to look again");
        assert_eq!(receiver, source, "same content");

        // The copy owns its values: writing one never reaches the other.
        source.set(7, 0, 0, 0);
        assert_eq!(receiver.get(0, 0, 0), 0);
        receiver.assign(receiver.clone());
        assert_eq!(receiver.get(0, 0, 0), 0, "itself");
    }

    #[test]
    fn seen_reports_a_new_handle_and_a_write_once() {
        let mut t = Table::new(1, 1, 1);
        let mut seen = Seen::default();
        // SAFETY: `t` is alive for each call.
        unsafe {
            assert!(seen.update(&t), "first sight of a table");
            assert!(!seen.update(&t));
            t.set(3, 0, 0, 0);
            assert!(seen.update(&t), "a write");
            assert!(!seen.update(&t));
            assert!(seen.update(std::ptr::null()), "detached");
            assert!(!seen.update(std::ptr::null()));
        }
    }
}
