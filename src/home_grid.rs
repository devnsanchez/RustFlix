use super::Luma;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

const FILE: &str = "accueil.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Block {
    Banner,
    Resume,
    RecentMovies,
    RecentShows,
}

impl Block {
    const ALL: [Self; 4] = [
        Self::Banner,
        Self::Resume,
        Self::RecentMovies,
        Self::RecentShows,
    ];

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Banner => "Reprendre la lecture",
            Self::Resume => "Continuer à regarder",
            Self::RecentMovies => "Films ajoutés récemment",
            Self::RecentShows => "Séries ajoutées récemment",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Column {
    Left,
    Right,
    Full,
}

pub(super) type Row = [Option<Block>; 2];

// A full-width block occupies both cells. A block never spans multiple rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct HomeGrid([Row; 4]);

impl Default for HomeGrid {
    fn default() -> Self {
        Self(Block::ALL.map(|b| [Some(b); 2]))
    }
}

impl HomeGrid {
    fn valid(&self) -> bool {
        Block::ALL
            .iter()
            .all(|b| self.0.iter().filter(|row| row.contains(&Some(*b))).count() == 1)
    }

    pub(super) fn load(dir: &Path) -> Self {
        fs::read(dir.join(FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .filter(Self::valid)
            .unwrap_or_default()
    }

    pub(super) fn rows(self) -> [Row; 4] {
        self.0
    }

    // Drop unavailable groups only while rendering. A missing neighbour frees
    // the whole row, but a deliberately empty half stays where the user put it.
    pub(super) fn visible_rows(
        self,
        wide: bool,
        available: impl Fn(Block) -> bool,
    ) -> impl Iterator<Item = Row> {
        self.0
            .into_iter()
            .flat_map(move |row| {
                let [left, right] = row.map(|b| b.filter(|&b| available(b)));
                let split = left != right && !wide;
                let expand = row.iter().all(Option::is_some) && (left.is_none() || right.is_none());
                let first = if split || expand {
                    [left.or(right); 2]
                } else {
                    [left, right]
                };
                let second = (split && left.is_some() && right.is_some()).then_some([right; 2]);
                [first, second.unwrap_or([None; 2])]
            })
            .filter(|row| row != &[None; 2])
    }

    pub(super) fn place(&mut self, block: &str, row: u32, column: &str) -> Result<(), String> {
        let block = Block::deserialize(serde_json::Value::String(block.into()))
            .map_err(|_| "Bloc inconnu.")?;
        let column = match column {
            "left" => Column::Left,
            "right" => Column::Right,
            "full" => Column::Full,
            _ => return Err("Choisissez left, right ou full.".into()),
        };
        if !(1..=4).contains(&row) {
            return Err("Choisissez une ligne entre 1 et 4.".into());
        }
        self.move_to(block, row as usize - 1, column)
    }

    pub(super) fn move_to(
        &mut self,
        block: Block,
        row: usize,
        column: Column,
    ) -> Result<(), String> {
        let [left, right] = self.0[row];
        let target = match column {
            Column::Full if left.is_some() && right.is_some() && left != right => {
                return Err("Déplacez d’abord l’autre bloc de cette ligne.".into());
            }
            Column::Full => left.or(right),
            Column::Left => left,
            Column::Right => right,
        };
        // Exchange the complete footprints before placing the block at its
        // new width. This also handles resizing in place and swapping sides.
        let displaced = target.filter(|&b| b != block);
        for cell in self.0.iter_mut().flatten() {
            if *cell == Some(block) {
                *cell = displaced;
            } else if *cell == displaced {
                *cell = None;
            }
        }
        match column {
            Column::Left => self.0[row][0] = Some(block),
            Column::Right => self.0[row][1] = Some(block),
            Column::Full => self.0[row] = [Some(block); 2],
        }
        debug_assert!(self.valid());
        Ok(())
    }
}

impl Luma {
    pub(super) fn save_home_grid(&mut self, grid: HomeGrid) -> Result<(), String> {
        let path = self.prefs.with_file_name(FILE);
        let tmp = path.with_extension("tmp");
        let bytes = serde_json::to_vec(&grid).map_err(|_| "Grille invalide.")?;
        fs::write(&tmp, bytes)
            .and_then(|_| fs::rename(&tmp, &path))
            .map_err(|_| "Impossible d’enregistrer la grille. Vérifiez le dossier de RustFlix.")?;
        self.home_grid = grid;
        self.scroll_home_to_top = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Block::*, Column::*, *};

    #[test]
    fn pair_swap_split_and_reflow_without_losing_positions() {
        let mut grid = HomeGrid::default();
        grid.move_to(RecentMovies, 2, Left).unwrap();
        grid.move_to(RecentShows, 2, Right).unwrap();
        let paired = grid;
        assert_eq!(grid.rows()[2], [Some(RecentMovies), Some(RecentShows)]);
        assert_eq!(grid.rows()[3], [None; 2]);
        assert!(grid.move_to(Resume, 2, Full).is_err());
        assert_eq!(grid, paired);
        assert_eq!(grid.visible_rows(true, |_| true).count(), 3);
        assert_eq!(
            grid.visible_rows(false, |_| true).collect::<Vec<_>>(),
            HomeGrid::default().rows()
        );
        assert_eq!(
            grid.visible_rows(true, |b| b == RecentShows)
                .collect::<Vec<_>>(),
            [[Some(RecentShows); 2]]
        );
        assert_eq!(grid.visible_rows(true, |_| false).count(), 0);
        grid.move_to(RecentShows, 2, Left).unwrap();
        assert_eq!(grid.rows()[2], [Some(RecentShows), Some(RecentMovies)]);
        grid.move_to(Banner, 2, Right).unwrap();
        assert_eq!(grid.rows()[0], [Some(RecentMovies); 2]);
        assert_eq!(grid.rows()[2], [Some(RecentShows), Some(Banner)]);
        grid.move_to(Banner, 3, Right).unwrap();
        assert_eq!(
            grid.visible_rows(true, |_| true).last(),
            Some([None, Some(Banner)])
        );
        grid.move_to(Banner, 3, Full).unwrap();
        assert_eq!(grid.rows()[3], [Some(Banner); 2]);
    }

    #[test]
    fn missing_or_inconsistent_layout_falls_back_to_resume_first() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let mut bad = HomeGrid::default();
        bad.0[1] = [Some(Resume), Some(RecentShows)];
        assert_eq!(HomeGrid::load(&dir), HomeGrid::default());
        for bytes in [serde_json::to_vec(&bad).unwrap(), b"[wrong".to_vec()] {
            fs::write(dir.join(FILE), bytes).unwrap();
            assert_eq!(HomeGrid::load(&dir), HomeGrid::default());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
