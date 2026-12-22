//! Checking expected effects after an action, and privacy masking of
//! captures.

use std::time::{Duration, Instant};

use serde::Serialize;

use crate::action::{Action, Capability, Expectation, RegionSpec};
use crate::error::{AutomationError, Result};
use crate::image::CapturedImage;

use super::{Engine, GateParams, Grants, RunState};

/// Per-channel difference that counts as a changed pixel.
const CHANGE_THRESHOLD: u8 = 24;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerificationResult {
    pub expectation: Expectation,
    pub ok: bool,
    pub detail: String,
}

/// Captures a region (gated as a verification read) with exclusions masked.
pub(super) fn capture_region(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    action: &Action,
    region: &RegionSpec,
) -> Result<CapturedImage> {
    let (rect, _) = engine.resolve_region(st, g, action, region)?;
    let cb = engine
        .backend
        .capture
        .as_ref()
        .ok_or(AutomationError::NoBackend(Capability::ScreenCapture))?;
    let mut params = GateParams::read(
        Capability::ScreenCapture,
        action,
        "Take a screenshot to check the result",
    );
    params.facts.verification = true;
    let ctx = engine.ctx(st, g, params, engine.step_deadline())?;
    let mut img = cb.capture(&ctx, rect)?;
    mask_excluded(engine, st, g, action, &mut img)?;
    Ok(img)
}

/// Blacks out Sky's own windows and windows excluded by the privacy filter.
/// Fails closed: if a filter is configured but windows cannot be listed, the
/// capture is refused.
pub(super) fn mask_excluded(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    action: &Action,
    img: &mut CapturedImage,
) -> Result<()> {
    if engine.backend.windows.is_none() {
        if engine.filter.is_some() {
            return Err(AutomationError::Denied(
                "privacy exclusions cannot be applied without window information".into(),
            ));
        }
        return Ok(());
    }
    let hidden = match engine.windows_all(st, g, action) {
        Ok((_, hidden)) => hidden,
        Err(e) if engine.filter.is_some() => {
            return Err(AutomationError::Denied(format!(
                "privacy exclusions cannot be applied: {e}"
            )))
        }
        Err(_) => return Ok(()),
    };
    for w in hidden {
        if let Some(r) = w.bounds.intersection(&img.origin) {
            let x0 = (i64::from(r.x) - i64::from(img.origin.x)) as usize;
            let y0 = (i64::from(r.y) - i64::from(img.origin.y)) as usize;
            let stride = img.width as usize * 4;
            for y in y0..y0 + r.height as usize {
                let row = y * stride;
                for px in img.rgba[row + x0 * 4..row + (x0 + r.width as usize) * 4]
                    .as_chunks_mut::<4>()
                    .0
                {
                    px.copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
    }
    Ok(())
}

/// Result of one check: `Ok(true)` met, `Ok(false)` not yet.
fn check_once(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    action: &Action,
    e: &Expectation,
    baseline: Option<&CapturedImage>,
) -> Result<(bool, String)> {
    let soft = |r: Result<(bool, String)>| match r {
        Err(AutomationError::NotFound(what)) => Ok((false, format!("not found: {what}"))),
        Err(AutomationError::Ambiguous { what, count }) => {
            Ok((false, format!("{what} matches {count} windows or elements")))
        }
        other => other,
    };
    soft((|| match e {
        Expectation::WindowExists { window } => {
            let (visible, _) = engine.windows_all(st, g, action)?;
            let ok = visible.iter().any(|w| window.matches(w));
            Ok((
                ok,
                format!(
                    "{} {}",
                    window.describe(),
                    if ok { "exists" } else { "does not exist" }
                ),
            ))
        }
        Expectation::WindowGone { window } => {
            let (visible, hidden) = engine.windows_all(st, g, action)?;
            let ok = !visible
                .iter()
                .chain(hidden.iter())
                .any(|w| window.matches(w));
            Ok((
                ok,
                format!(
                    "{} {}",
                    window.describe(),
                    if ok { "is gone" } else { "is still open" }
                ),
            ))
        }
        Expectation::WindowFocused { window } => {
            let f = engine.focused_window(st, g, action)?;
            let ok = f.as_ref().is_some_and(|f| !f.is_sky && window.matches(f));
            Ok((
                ok,
                format!(
                    "{} {}",
                    window.describe(),
                    if ok { "is in front" } else { "is not in front" }
                ),
            ))
        }
        Expectation::WindowBounds {
            window,
            bounds,
            tolerance,
        } => {
            let w = engine.resolve_window(st, g, action, window)?;
            let ok = w.bounds.approx_eq(bounds, *tolerance);
            Ok((
                ok,
                format!(
                    "{} is at {}×{} ({}, {})",
                    window.describe(),
                    w.bounds.width,
                    w.bounds.height,
                    w.bounds.x,
                    w.bounds.y
                ),
            ))
        }
        Expectation::ElementExists { window, query }
        | Expectation::ElementGone { window, query }
        | Expectation::ElementValue { window, query, .. }
        | Expectation::ElementChecked { window, query, .. } => {
            let w = engine.resolve_window(st, g, action, window)?;
            let tree = engine.tree(st, g, action, &w, None)?;
            let found: Vec<_> = tree.find_all(query).collect();
            let q = query.describe();
            match e {
                Expectation::ElementExists { .. } => {
                    Ok((!found.is_empty(), format!("{q}: {} match(es)", found.len())))
                }
                Expectation::ElementGone { .. } => {
                    Ok((found.is_empty(), format!("{q}: {} match(es)", found.len())))
                }
                Expectation::ElementValue { value, .. } => {
                    let el = found
                        .first()
                        .ok_or_else(|| AutomationError::NotFound(q.clone()))?;
                    if el.state.secure {
                        return Err(AutomationError::SecureField);
                    }
                    let ok = el.value.as_deref() == Some(value.as_str());
                    Ok((
                        ok,
                        format!(
                            "{q} {}",
                            if ok {
                                "has the expected value"
                            } else {
                                "has a different value"
                            }
                        ),
                    ))
                }
                Expectation::ElementChecked { checked, .. } => {
                    let el = found
                        .first()
                        .ok_or_else(|| AutomationError::NotFound(q.clone()))?;
                    let ok = el.state.checked == Some(*checked);
                    Ok((ok, format!("{q} checked = {:?}", el.state.checked)))
                }
                _ => unreachable!("matched above"),
            }
        }
        Expectation::ClipboardText { text } => {
            let cb = engine
                .backend
                .clipboard
                .as_ref()
                .ok_or(AutomationError::NoBackend(Capability::ClipboardRead))?;
            let mut params =
                GateParams::read(Capability::ClipboardRead, action, "Check the clipboard");
            params.facts.verification = true;
            let ctx = engine.ctx(st, g, params, engine.step_deadline())?;
            let ok = cb.read_text(&ctx)?.as_deref() == Some(text.as_str());
            Ok((
                ok,
                format!(
                    "clipboard {}",
                    if ok {
                        "has the expected text"
                    } else {
                        "differs"
                    }
                ),
            ))
        }
        Expectation::RegionChanged { region } => {
            let before = baseline.ok_or_else(|| AutomationError::Backend("no baseline".into()))?;
            let after = capture_region(engine, st, g, action, region)?;
            let frac = before.diff_fraction(&after, CHANGE_THRESHOLD);
            Ok((
                frac > 0.0,
                format!("{:.2} % of the region changed", frac * 100.0),
            ))
        }
        Expectation::TextVisible { region, text } => {
            let img = capture_region(engine, st, g, action, region)?;
            let ocr =
                engine.backend.ocr.as_ref().ok_or_else(|| {
                    AutomationError::unsupported("OCR", "no OCR engine is installed")
                })?;
            let mut params = GateParams::read(
                Capability::ScreenCapture,
                action,
                "Read text to check the result",
            );
            params.facts.verification = true;
            let ctx = engine.ctx(st, g, params, engine.step_deadline())?;
            let words = ocr.recognize(&ctx, &img)?;
            let joined = words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            let ok = joined.contains(&text.to_lowercase());
            Ok((
                ok,
                format!("text {}", if ok { "found" } else { "not found" }),
            ))
        }
    })())
}

/// Polls every expectation until all are met or `timeout` passes.
pub(super) fn verify(
    engine: &Engine,
    st: &RunState,
    g: &mut Grants,
    action: &Action,
    expectations: &[Expectation],
    baselines: &[Option<CapturedImage>],
    timeout: Duration,
) -> Result<Vec<VerificationResult>> {
    let until = Instant::now() + timeout;
    let mut results: Vec<Option<VerificationResult>> = vec![None; expectations.len()];
    loop {
        for (i, e) in expectations.iter().enumerate() {
            if results[i].as_ref().is_some_and(|r| r.ok) {
                continue;
            }
            let (ok, detail) = check_once(engine, st, g, action, e, baselines[i].as_ref())?;
            results[i] = Some(VerificationResult {
                expectation: e.clone(),
                ok,
                detail,
            });
        }
        let all_ok = results.iter().all(|r| r.as_ref().is_some_and(|r| r.ok));
        if all_ok || Instant::now() >= until {
            break;
        }
        super::interruptible_sleep(st, engine.config.verify_poll)?;
    }
    Ok(results.into_iter().flatten().collect())
}
