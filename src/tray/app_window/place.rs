//! 閉じたウィンドウの大きさ・位置・拡大率を控え、次に開くときに戻す (→ docs/architecture.md「アプリのウィンドウ」)。
//!
//! 画面の上の位置は、ディスプレイごとに拡大率が違っても1つに決まる座標で持つ (`DESKTOP_IN_PIXELS`)。

use std::path::Path;

use serde::{Deserialize, Serialize};
use tao::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, Position, Size};
use tao::monitor::MonitorHandle;
use tao::window::Window;

use super::platform;

/// 中身の大きさの既定と、縮められる下限。
pub const DEFAULT_SIZE: LogicalSize<f64> = LogicalSize::new(1200.0, 800.0);
pub const MIN_SIZE: LogicalSize<f64> = LogicalSize::new(400.0, 500.0);

/// 画面の全体の座標が、Windows では画素、macOS と Linux では拡大率によらない単位。
const DESKTOP_IN_PIXELS: bool = cfg!(windows);

/// 動かせるとみなすのに要る、タイトルバーの見えている幅。
const GRAB_WIDTH: f64 = 100.0;
/// タイトルバーの上端から、つかむ所までの高さ。
const GRAB_DEPTH: f64 = 16.0;
/// 画面からはみ出していてもよい幅。Windows のウィンドウは、見えない枠の分だけ画面からはみ出す。
const OVERHANG: f64 = 16.0;

/// 最大化していないときのウィンドウの、画面の上の左上の位置と、中身の大きさ (拡大率によらない単位)。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 知らせを受けた時の、ウィンドウの状態。
pub enum Shown {
    Normal(Place),
    /// 最大化している。macOS の「拡大/縮小」は、ふつうの大きさの1つとして扱う。
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Maximized,
    /// 全画面か、しまっている。終われば前の状態に戻る。
    Away,
}

/// 次に開くウィンドウに戻すもの。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Remembered {
    pub place: Option<Place>,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default = "actual_size")]
    pub zoom: f64,
}

fn actual_size() -> f64 {
    1.0
}

impl Default for Remembered {
    fn default() -> Self {
        Self {
            place: None,
            maximized: false,
            zoom: actual_size(),
        }
    }
}

impl Remembered {
    /// 無いか読めなければ、既定のもの。
    pub fn load(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Self::default(),
            Err(error) => {
                tracing::warn!(%error, "failed to read the window place");
                return Self::default();
            }
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(read) => read.usable(),
            Err(error) => {
                tracing::warn!(%error, "ignored an unreadable window place");
                Self::default()
            }
        }
    }

    pub fn save(&self, path: &Path) {
        let text = serde_json::to_string(self).expect("the window place is plain numbers");
        if let Err(error) = std::fs::write(path, text) {
            tracing::warn!(%error, "failed to save the window place");
        }
    }

    /// ウィンドウにできない値を除く。小さすぎる大きさ (タイル型のデスクトップが並べたものなど) は、下限まで広げる。
    fn usable(self) -> Self {
        // 桁の大きすぎる値は、OS に渡す整数に収まらない。
        let usable = |place: &Place| {
            [place.x, place.y, place.width, place.height]
                .iter()
                .all(|value| value.abs() < 100_000.0)
        };
        Self {
            place: self.place.filter(usable).map(|place| Place {
                width: place.width.max(MIN_SIZE.width),
                height: place.height.max(MIN_SIZE.height),
                ..place
            }),
            zoom: if (0.25..=5.0).contains(&self.zoom) {
                self.zoom
            } else {
                actual_size()
            },
            ..self
        }
    }
}

/// 画面のうち、ウィンドウを置ける範囲。
#[derive(Debug, Clone, Copy, PartialEq)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Area {
    fn of(monitor: &MonitorHandle) -> Self {
        let (position, size) = platform::work_area(monitor);
        let pixels = pixels_per_desktop(monitor.scale_factor());
        Self {
            x: f64::from(position.x) / pixels,
            y: f64::from(position.y) / pixels,
            width: f64::from(size.width) / pixels,
            height: f64::from(size.height) / pixels,
        }
    }

    fn all(window: &Window) -> Vec<Self> {
        window
            .available_monitors()
            .map(|monitor| Self::of(&monitor))
            .collect()
    }

    /// `at` に置いた幅 `width` のウィンドウの、タイトルバーの見えている幅。つかめなければ無し。
    fn grab_width(&self, (x, y): (f64, f64), width: f64, unit: f64) -> Option<f64> {
        let shown = (x + width).min(self.x + self.width) - x.max(self.x);
        let grab = y + GRAB_DEPTH * unit;
        (shown >= GRAB_WIDTH * unit && grab >= self.y && grab < self.y + self.height)
            .then_some(shown)
    }
}

/// `at` に置いた幅 `width` のウィンドウの、タイトルバーがいちばん広く見えている画面。つかめる画面が無ければ無し。
fn area_at(areas: &[Area], at: (f64, f64), width: f64, unit: f64) -> Option<Area> {
    areas
        .iter()
        .filter_map(|area| Some((area.grab_width(at, width, unit)?, *area)))
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
        .map(|(_, area)| area)
}

/// 画面の座標の1つ分の画素の数。
fn pixels_per_desktop(scale: f64) -> f64 {
    if DESKTOP_IN_PIXELS { 1.0 } else { scale }
}

/// 拡大率によらない長さ1つ分の、画面の座標での長さ。
fn desktop_per_logical(scale: f64) -> f64 {
    if DESKTOP_IN_PIXELS { scale } else { 1.0 }
}

fn desktop_position(x: f64, y: f64) -> Position {
    if DESKTOP_IN_PIXELS {
        PhysicalPosition::new(x.round() as i32, y.round() as i32).into()
    } else {
        LogicalPosition::new(x, y).into()
    }
}

/// `area` に収まるウィンドウの位置と、中身の大きさ。`wanted` が無ければ中央に置く。`frame` は枠とタイトルバーの大きさ。
///
/// 既定の大きさは、ノートパソコンの画面 (1920×1080 の 150%・1366×768 など) を越える。越えたまま中央に置くと、
/// タイトルバーが画面の上に出て、動かすことも閉じることもできなくなる。
fn fit_in(
    area: Area,
    inner: (f64, f64),
    frame: (f64, f64),
    wanted: Option<(f64, f64)>,
) -> ((f64, f64), (f64, f64)) {
    let fit = |origin: f64, area: f64, inner: f64, frame: f64, wanted: Option<f64>| {
        let size = inner.min(area - frame).max(1.0);
        let room = area - (size + frame);
        let at = wanted.map_or(room / 2.0, |wanted| wanted - origin);
        ((origin + at.clamp(0.0, room.max(0.0))).round(), size)
    };
    let (x, width) = fit(area.x, area.width, inner.0, frame.0, wanted.map(|at| at.0));
    let (y, height) = fit(area.y, area.height, inner.1, frame.1, wanted.map(|at| at.1));
    ((x, y), (width, height))
}

/// 前の位置 `at` に開くときの、位置と中身の大きさ。タイトルバーをつかめる画面がそのままなら変えず、画面より大きければ
/// 収める。ディスプレイを外したなどで見えない所に出るなら、大きさだけを戻して `current` の中央に置く。
fn reopen_in(
    areas: &[Area],
    current: Area,
    inner: (f64, f64),
    frame: (f64, f64),
    at: (f64, f64),
    unit: f64,
) -> ((f64, f64), (f64, f64)) {
    let outer = (inner.0 + frame.0, inner.1 + frame.1);
    let Some(area) = area_at(areas, at, outer.0, unit) else {
        return fit_in(current, inner, frame, None);
    };
    let overhang = OVERHANG * unit;
    if outer.0 <= area.width + overhang && outer.1 <= area.height + overhang {
        (at, inner)
    } else {
        fit_in(area, inner, frame, Some(at))
    }
}

/// 新しいウィンドウの置き方。
#[derive(Debug, Clone, Copy)]
pub enum Wanted {
    Centered,
    /// 前に閉じた所。
    Reopened(Place),
    /// ほかのウィンドウの所から少しずらす。
    Beside(Place),
}

impl Wanted {
    pub fn size(&self) -> LogicalSize<f64> {
        match self {
            Self::Centered => DEFAULT_SIZE,
            Self::Reopened(place) | Self::Beside(place) => {
                LogicalSize::new(place.width, place.height)
            }
        }
    }
}

/// 作ったばかりの、まだ出していないウィンドウを置き、置いた所を返す。
pub fn put(window: &Window, wanted: Wanted) -> Place {
    let at = match wanted {
        Wanted::Centered => None,
        Wanted::Reopened(place) => Some((place.x, place.y)),
        Wanted::Beside(place) => {
            let offset = (30.0 * desktop_per_logical(window.scale_factor())).round();
            Some((place.x + offset, place.y + offset))
        }
    };
    if let Some((x, y)) = at {
        // 先に動かす。Windows では、移った先のディスプレイの拡大率で、大きさと枠の画素の数が変わる。
        window.set_outer_position(desktop_position(x, y));
        if DESKTOP_IN_PIXELS {
            window.set_inner_size(wanted.size());
        }
    }
    let scale = window.scale_factor();
    let unit = desktop_per_logical(scale);
    let pixels = pixels_per_desktop(scale);
    let (inner_size, outer_size) = (window.inner_size(), window.outer_size());
    let inner = (
        f64::from(inner_size.width) / pixels,
        f64::from(inner_size.height) / pixels,
    );
    let frame = (
        f64::from(outer_size.width.saturating_sub(inner_size.width)) / pixels,
        f64::from(outer_size.height.saturating_sub(inner_size.height)) / pixels,
    );
    let (mut position, mut size) = (at.unwrap_or_default(), inner);
    if let Some(current) = window
        .current_monitor()
        .or_else(|| window.primary_monitor())
        .map(|monitor| Area::of(&monitor))
    {
        (position, size) = match (wanted, at) {
            (Wanted::Reopened(_), Some(at)) => {
                reopen_in(&Area::all(window), current, inner, frame, at, unit)
            }
            (_, Some(at)) => {
                // FIX: Linux の tao (0.38.0) は、出していないウィンドウがあるディスプレイとして、いつも主のものを返す。
                let area = area_at(&Area::all(window), at, inner.0 + frame.0, unit);
                fit_in(area.unwrap_or(current), inner, frame, Some(at))
            }
            _ => fit_in(current, inner, frame, None),
        };
        if size != inner {
            window.set_inner_size(desktop_size(size));
        }
        window.set_outer_position(desktop_position(position.0, position.1));
    }
    Place {
        x: position.0,
        y: position.1,
        width: size.0 / unit,
        height: size.1 / unit,
    }
}

/// 最大化したまま別のディスプレイへ移したウィンドウの、最大化をやめたときの所。開き直したときも、そのディスプレイで最大化するように。
pub fn follow_maximized(window: &Window, place: Place) -> Place {
    let Some(monitor) = window.current_monitor() else {
        return place;
    };
    let unit = desktop_per_logical(monitor.scale_factor());
    move_to(&Area::all(window), Area::of(&monitor), place, unit)
}

/// `place` が `area` のものでなければ、同じ大きさで `area` の中央へ移す。OS と同じく、いちばん広く重なる画面のものとみなす。
fn move_to(areas: &[Area], area: Area, place: Place, unit: f64) -> Place {
    let inner = (place.width * unit, place.height * unit);
    let overlap = |area: &Area| {
        let shared = |at: f64, size: f64, origin: f64, length: f64| {
            ((at + size).min(origin + length) - at.max(origin)).max(0.0)
        };
        shared(place.x, inner.0, area.x, area.width) * shared(place.y, inner.1, area.y, area.height)
    };
    let here = overlap(&area);
    if here > 0.0 && areas.iter().all(|other| overlap(other) <= here) {
        return place;
    }
    let ((x, y), _) = fit_in(area, inner, (0.0, 0.0), None);
    Place { x, y, ..place }
}

fn desktop_size((width, height): (f64, f64)) -> Size {
    if DESKTOP_IN_PIXELS {
        PhysicalSize::new(width.round() as u32, height.round() as u32).into()
    } else {
        LogicalSize::new(width, height).into()
    }
}

/// tao の位置と大きさから読んだ、今の所。
#[cfg(not(target_os = "linux"))]
pub fn read(window: &Window) -> Option<Place> {
    let scale = window.scale_factor();
    let pixels = pixels_per_desktop(scale);
    let position = window.outer_position().ok()?;
    let size = window.inner_size().to_logical::<f64>(scale);
    Some(Place {
        x: f64::from(position.x) / pixels,
        y: f64::from(position.y) / pixels,
        width: size.width,
        height: size.height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area {
        x: 0.0,
        y: 0.0,
        width: 1920.0,
        height: 1032.0,
    };
    const LEFT: Area = Area {
        x: -1920.0,
        ..SCREEN
    };
    const INNER: (f64, f64) = (1200.0, 800.0);
    const FRAME: (f64, f64) = (16.0, 39.0);

    #[test]
    fn windows_fit_in_the_work_area() {
        // 1920×1080 の 100%。中央に置く。
        assert_eq!(
            fit_in(SCREEN, INNER, FRAME, None),
            ((352.0, 97.0), (1200.0, 800.0))
        );
        // 1920×1080 の 150%。高さだけを縮め、上の端から置く。
        assert_eq!(
            fit_in(SCREEN, (1800.0, 1200.0), (22.0, 56.0), None),
            ((49.0, 0.0), (1800.0, 976.0))
        );
        // 左の画面で、ずらして開く2つめが下と右へはみ出さない。
        assert_eq!(
            fit_in(LEFT, INNER, FRAME, Some((-500.0, 300.0))),
            ((-1216.0, 193.0), (1200.0, 800.0))
        );
    }

    #[test]
    fn reopened_windows_keep_their_place_while_the_title_bar_is_in_reach() {
        let areas = [SCREEN, LEFT];
        for at in [
            (100.0, 50.0),
            (-1900.0, 50.0),
            // 右と下へはみ出していても、つかめれば動かさない。
            (1800.0, 900.0),
            // 画面の左半分に揃えたウィンドウは、見えない枠の分だけ外に出る。
            (-7.0, 0.0),
        ] {
            assert_eq!(
                reopen_in(&areas, SCREEN, INNER, FRAME, at, 1.0),
                (at, INNER),
                "{at:?}"
            );
        }
    }

    #[test]
    fn reopened_windows_out_of_reach_are_centered_with_their_size() {
        let centered = ((352.0, 97.0), INNER);
        for at in [
            // 左のディスプレイを外した。
            (-1900.0, 50.0),
            (1850.0, 50.0),
            (100.0, -200.0),
            (100.0, 1030.0),
        ] {
            assert_eq!(
                reopen_in(&[SCREEN], SCREEN, INNER, FRAME, at, 1.0),
                centered,
                "{at:?}"
            );
        }
    }

    #[test]
    fn a_window_across_two_screens_belongs_to_the_one_showing_more_of_it() {
        let wide = Area {
            x: 1920.0,
            width: 2560.0,
            ..SCREEN
        };
        let inner = (2000.0, 800.0);
        assert_eq!(
            reopen_in(&[SCREEN, wide], SCREEN, inner, FRAME, (1770.0, 50.0), 1.0),
            ((1770.0, 50.0), inner)
        );
    }

    #[test]
    fn a_window_maximized_on_another_screen_moves_there() {
        let place = Place {
            x: 100.0,
            y: 50.0,
            width: 900.0,
            height: 700.0,
        };
        let areas = [SCREEN, LEFT];
        assert_eq!(move_to(&areas, SCREEN, place, 1.0), place);
        assert_eq!(
            move_to(&areas, LEFT, place, 1.0),
            Place {
                x: -1410.0,
                y: 166.0,
                ..place
            }
        );
        // 上下に並ぶ画面の境目にまたがり、タイトルバーだけが上の画面にある。下で最大化しても、元の所を変えない。
        let below = Area {
            y: 1032.0,
            ..SCREEN
        };
        let across = Place { y: 900.0, ..place };
        assert_eq!(move_to(&[SCREEN, below], below, across, 1.0), across);
    }

    #[test]
    fn windows_below_a_taskbar_at_the_top_keep_their_place() {
        let below = Area { y: 48.0, ..SCREEN };
        let at = (100.0, 48.0);
        assert_eq!(
            reopen_in(&[below], below, INNER, FRAME, at, 1.0),
            (at, INNER)
        );
        // タスクバーを上に移す前の位置は、タイトルバーが隠れる。
        assert_eq!(
            reopen_in(&[below], below, INNER, FRAME, (100.0, 0.0), 1.0),
            ((352.0, 145.0), INNER)
        );
    }

    #[test]
    fn reopened_windows_larger_than_the_screen_are_shrunk() {
        assert_eq!(
            reopen_in(
                &[SCREEN],
                SCREEN,
                (2400.0, 800.0),
                FRAME,
                (100.0, 50.0),
                1.0
            ),
            ((0.0, 50.0), (1904.0, 800.0))
        );
    }

    #[test]
    fn the_remembered_place_survives_a_restart() {
        let tmp = crate::test_support::TempDir::new("window-place");
        let path = tmp.path().join("weblav.window");
        assert_eq!(Remembered::load(&path), Remembered::default());
        let remembered = Remembered {
            place: Some(Place {
                x: -1500.0,
                y: 40.5,
                width: 900.0,
                height: 700.0,
            }),
            maximized: true,
            zoom: 1.25,
        };
        remembered.save(&path);
        assert_eq!(Remembered::load(&path), remembered);
    }

    #[test]
    fn unusable_places_are_ignored() {
        let tmp = crate::test_support::TempDir::new("window-place-unusable");
        let path = tmp.path().join("weblav.window");
        for text in [
            "",
            "not json",
            r#"{"place":{"x":1e12,"y":0,"width":900,"height":700},"zoom":0}"#,
        ] {
            std::fs::write(&path, text).expect("控えを書けるはず");
            assert_eq!(Remembered::load(&path), Remembered::default(), "{text}");
        }
    }

    #[test]
    fn places_smaller_than_the_minimum_are_widened() {
        let tmp = crate::test_support::TempDir::new("window-place-small");
        let path = tmp.path().join("weblav.window");
        std::fs::write(&path, r#"{"place":{"x":5,"y":6,"width":10,"height":300}}"#)
            .expect("控えを書けるはず");
        assert_eq!(
            Remembered::load(&path).place,
            Some(Place {
                x: 5.0,
                y: 6.0,
                width: MIN_SIZE.width,
                height: MIN_SIZE.height,
            })
        );
    }
}
