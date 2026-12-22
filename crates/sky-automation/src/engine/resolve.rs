//! Resolving selectors, targets and regions against the live desktop.
//! Every read goes through the permission gate.

use std::time::{Duration, Instant};

use crate::action::{Action, Capability, RegionSpec, Target};
use crate::error::{AutomationError, LimitKind, Result};
use crate::geometry::{Monitor, MonitorsExt, Point, Rect};
use crate::image::MAX_CAPTURE_PIXELS;
use crate::model::{Element, ElementQuery, WindowInfo, WindowSelector};

use super::{Engine, GateParams, Grants, RunState};

/// A resolved pointer target.
pub(crate) struct Resolved {
    pub point: Point,
    pub window: Option<WindowInfo>,
    pub element: Option<Element>,
}

impl Engine {
    pub(crate) fn monitors(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
    ) -> Result<Vec<Monitor>> {
        let wb = self
            .backend
            .windows
            .as_ref()
            .ok_or(AutomationError::NoBackend(Capability::ObserveWindows))?;
        let ctx = self.ctx(
            st,
            g,
            GateParams::read(
                Capability::ObserveWindows,
                action,
                "Read the monitor layout",
            ),
            self.step_deadline(),
        )?;
        wb.monitors(&ctx)
    }

    /// All windows, with Sky's own marked and excluded ones removed.
    pub(crate) fn windows_all(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
    ) -> Result<(Vec<WindowInfo>, Vec<WindowInfo>)> {
        let wb = self
            .backend
            .windows
            .as_ref()
            .ok_or(AutomationError::NoBackend(Capability::ObserveWindows))?;
        let ctx = self.ctx(
            st,
            g,
            GateParams::read(Capability::ObserveWindows, action, "List open windows"),
            self.step_deadline(),
        )?;
        let mut visible = Vec::new();
        let mut hidden = Vec::new();
        for mut w in wb.windows(&ctx)? {
            w.is_sky = w.pid.is_some_and(|p| self.config.own_pids.contains(&p));
            let excluded = self.filter.as_ref().and_then(|f| f.exclusion(&w)).is_some();
            if w.is_sky || excluded {
                hidden.push(w);
            } else {
                visible.push(w);
            }
        }
        Ok((visible, hidden))
    }

    /// The window that is on top at `p`: the first visible window, front to back, whose bounds
    /// contain the point. Sky's own windows are included and marked, unlike in `windows_all`.
    /// `None` when no window covers the point (the desktop). Backends report the stacking order
    /// front to back; one that cannot must not be used for pointer input.
    pub(crate) fn top_window_at(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
        p: Point,
    ) -> Result<Option<WindowInfo>> {
        let wb = self
            .backend
            .windows
            .as_ref()
            .ok_or(AutomationError::NoBackend(Capability::ObserveWindows))?;
        let ctx = self.ctx(
            st,
            g,
            GateParams::read(
                Capability::ObserveWindows,
                action,
                "Check which window is under the pointer",
            ),
            self.step_deadline(),
        )?;
        Ok(wb
            .windows(&ctx)?
            .into_iter()
            .filter(|w| !w.minimized && w.bounds.contains(p))
            .map(|mut w| {
                w.is_sky = w.pid.is_some_and(|pid| self.config.own_pids.contains(&pid));
                w
            })
            .next())
    }

    pub(crate) fn focused_window(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
    ) -> Result<Option<WindowInfo>> {
        let wb = self
            .backend
            .windows
            .as_ref()
            .ok_or(AutomationError::NoBackend(Capability::ObserveWindows))?;
        let ctx = self.ctx(
            st,
            g,
            GateParams::read(
                Capability::ObserveWindows,
                action,
                "Check which window is in front",
            ),
            self.step_deadline(),
        )?;
        Ok(wb.focused_window(&ctx)?.map(|mut w| {
            w.is_sky = w.pid.is_some_and(|p| self.config.own_pids.contains(&p));
            w
        }))
    }

    /// Finds exactly one window. Sky's own and excluded windows are refused.
    pub(crate) fn resolve_window(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
        sel: &WindowSelector,
    ) -> Result<WindowInfo> {
        let (visible, hidden) = self.windows_all(st, g, action)?;
        if let Some(w) = hidden.iter().find(|w| sel.matches(w)) {
            if w.is_sky {
                return Err(AutomationError::SelfTarget);
            }
            let reason = self
                .filter
                .as_ref()
                .and_then(|f| f.exclusion(w))
                .unwrap_or_else(|| "excluded".into());
            return Err(AutomationError::Denied(format!(
                "the window is excluded from automation: {reason}"
            )));
        }
        let mut matches: Vec<WindowInfo> = visible.into_iter().filter(|w| sel.matches(w)).collect();
        match matches.len() {
            0 => Err(AutomationError::NotFound(sel.describe())),
            1 => Ok(matches.remove(0)),
            n => {
                // Several windows match: prefer the focused one, never guess
                // otherwise.
                if let Some(pos) = matches.iter().position(|w| w.focused) {
                    Ok(matches.swap_remove(pos))
                } else {
                    Err(AutomationError::Ambiguous {
                        what: sel.describe(),
                        count: n,
                    })
                }
            }
        }
    }

    /// Reads a window's tree, removing values of protected fields.
    pub(crate) fn tree(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
        window: &WindowInfo,
        max_depth: Option<u32>,
    ) -> Result<Element> {
        let ab = self
            .backend
            .accessibility
            .as_ref()
            .ok_or(AutomationError::NoBackend(Capability::ObserveUi))?;
        let mut params = GateParams::read(
            Capability::ObserveUi,
            action,
            format!("Read the controls of \"{}\"", window.title),
        );
        params.app = window.app_name.clone();
        let ctx = self.ctx(st, g, params, self.step_deadline())?;
        let mut limits = self.config.tree_limits;
        if let Some(d) = max_depth {
            limits.max_depth = limits.max_depth.min(d);
        }
        let mut tree = ab.tree(&ctx, window, limits)?;
        let count = sanitize_tree(&mut tree);
        if count > limits.max_nodes {
            return Err(AutomationError::Limit {
                kind: LimitKind::TreeSize,
                detail: format!("{count} elements, the limit is {}", limits.max_nodes),
            });
        }
        Ok(tree)
    }

    pub(crate) fn resolve_element(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
        window: &WindowInfo,
        query: &ElementQuery,
    ) -> Result<Element> {
        let tree = self.tree(st, g, action, window, None)?;
        let matches: Vec<&Element> = tree.find_all(query).collect();
        let picked = match (matches.len(), query.index) {
            (0, _) => None,
            (_, Some(i)) => matches.get(i).copied(),
            (1, None) => Some(matches[0]),
            (n, None) => {
                return Err(AutomationError::Ambiguous {
                    what: query.describe(),
                    count: n,
                })
            }
        };
        let mut e = picked.cloned().ok_or_else(|| {
            AutomationError::NotFound(format!("{} in \"{}\"", query.describe(), window.title))
        })?;
        e.children.clear();
        Ok(e)
    }

    pub(crate) fn resolve_target(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
        t: &Target,
    ) -> Result<Resolved> {
        match t {
            Target::Point { x, y } => {
                let p = Point::new(*x, *y);
                if self.backend.windows.is_some() {
                    let mons = self.monitors(st, g, action)?;
                    if !mons.is_on_screen(p) {
                        return Err(AutomationError::Invalid(format!(
                            "({x}, {y}) is not on any monitor"
                        )));
                    }
                }
                Ok(Resolved {
                    point: p,
                    window: None,
                    element: None,
                })
            }
            Target::WindowRelative { window, x, y } => {
                let w = self.resolve_window(st, g, action, window)?;
                let p = Point::new(w.bounds.x.saturating_add(*x), w.bounds.y.saturating_add(*y));
                if !w.bounds.contains(p) {
                    return Err(AutomationError::Invalid(format!(
                        "offset ({x}, {y}) is outside \"{}\"",
                        w.title
                    )));
                }
                Ok(Resolved {
                    point: p,
                    window: Some(w),
                    element: None,
                })
            }
            Target::Element { window, query } => {
                let w = self.resolve_window(st, g, action, window)?;
                let e = self.resolve_element(st, g, action, &w, query)?;
                let b = e.bounds.filter(|b| !b.is_empty()).ok_or_else(|| {
                    AutomationError::NotFound(format!("screen position of {}", query.describe()))
                })?;
                if !e.state.visible {
                    return Err(AutomationError::NotFound(format!(
                        "{} is not visible",
                        query.describe()
                    )));
                }
                Ok(Resolved {
                    point: b.center(),
                    window: Some(w),
                    element: Some(e),
                })
            }
        }
    }

    /// Resolves a region and clamps it to the screens.
    pub(crate) fn resolve_region(
        &self,
        st: &RunState,
        g: &mut Grants,
        action: &Action,
        r: &RegionSpec,
    ) -> Result<(Rect, Option<WindowInfo>)> {
        let mons = self.monitors(st, g, action)?;
        let desktop = mons
            .virtual_desktop()
            .ok_or_else(|| AutomationError::Backend("no monitors reported".into()))?;
        let (raw, window) = match r {
            RegionSpec::Screen => (desktop, None),
            RegionSpec::Monitor { id } => {
                let m = mons
                    .iter()
                    .find(|m| &m.id == id)
                    .ok_or_else(|| AutomationError::NotFound(format!("monitor {id}")))?;
                (m.bounds, None)
            }
            RegionSpec::Window { window } => {
                let w = self.resolve_window(st, g, action, window)?;
                (w.bounds, Some(w))
            }
            RegionSpec::Element { window, query } => {
                let w = self.resolve_window(st, g, action, window)?;
                let e = self.resolve_element(st, g, action, &w, query)?;
                let b = e.bounds.ok_or_else(|| {
                    AutomationError::NotFound(format!("screen position of {}", query.describe()))
                })?;
                (b, Some(w))
            }
            RegionSpec::Rect { rect } => (*rect, None),
        };
        let rect = raw
            .intersection(&desktop)
            .ok_or_else(|| AutomationError::Invalid("the region is off screen".into()))?;
        if rect.area() > MAX_CAPTURE_PIXELS {
            return Err(AutomationError::Limit {
                kind: LimitKind::CaptureSize,
                detail: format!("{}×{} pixels", rect.width, rect.height),
            });
        }
        Ok((rect, window))
    }

    /// Retries `f` while it fails with `NotFound`, for up to `wait`.
    pub(crate) fn with_wait<T>(
        &self,
        st: &RunState,
        wait: Option<u64>,
        mut f: impl FnMut() -> Result<T>,
    ) -> Result<T> {
        let until = Instant::now() + Duration::from_millis(wait.unwrap_or(0));
        loop {
            match f() {
                Err(AutomationError::NotFound(what)) if Instant::now() < until => {
                    let _ = what;
                    super::interruptible_sleep(st, Duration::from_millis(100))?;
                }
                other => return other,
            }
        }
    }
}

/// Removes values of protected elements and returns the node count.
pub(crate) fn sanitize_tree(e: &mut Element) -> usize {
    if e.state.secure {
        e.value = None;
    }
    1 + e.children.iter_mut().map(sanitize_tree).sum::<usize>()
}
