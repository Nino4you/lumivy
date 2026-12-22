//! Lumivy Lens overlay (feature `lens`, browser only). Highlights every
//! element whose DOM changes and counts the changes since the last user
//! input. It watches the page with a `MutationObserver` and draws
//! into its own fixed layer, so the renderer and the app's DOM stay
//! untouched. Alt+Shift+L hides and shows it. Below the counts it lists what
//! Lens Doctor finds; the console has the full text.

use lumivy_core::lens::doctor;
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = "
let layer = null;
let panel = null;
let counts = null;
let doctor = null;
let on = true;
let burst = 0;
let total = 0;
let fresh = false;
let hydration = '';
let findings = [];

function plural(n) {
    return n + (n === 1 ? ' DOM update' : ' DOM updates');
}

function label() {
    const shown = findings.slice(-5);
    const more = findings.length - shown.length;
    doctor.style.display = findings.length ? '' : 'none';
    doctor.textContent = 'Lens Doctor: ' + findings.length + (findings.length === 1 ? ' finding' : ' findings') + ', details in the console' + shown.map((f) => '\\n' + f).join('') + (more ? '\\n(' + more + ' earlier)' : '');
    counts.textContent = 'Lumivy Lens: ' + plural(burst) + ' since the last input, ' + total + ' total.' + (hydration ? ' Hydration: ' + hydration + '.' : '') + ' Alt+Shift+L hides';
}

function flash(el) {
    const r = el.getBoundingClientRect();
    if (!r.width && !r.height) return;
    const b = document.createElement('div');
    b.setAttribute('data-lumivy-lens-flash', '');
    b.style.cssText = 'position:fixed;box-sizing:border-box;left:' + r.left + 'px;top:' + r.top + 'px;width:' + r.width + 'px;height:' + r.height + 'px;outline:2px solid #e0109a;background:rgba(224,16,154,.12);transition:opacity .6s;';
    layer.appendChild(b);
    requestAnimationFrame(() => requestAnimationFrame(() => { b.style.opacity = '0'; }));
    setTimeout(() => b.remove(), 700);
}

export function lumivy_lens_hydration(text) {
    hydration = text || '';
    if (panel) label();
}
export function lumivy_lens_finding(line, text, hint) {
    findings.push(line);
    console[hint ? 'info' : 'warn']('[Lens Doctor] ' + text);
    if (panel) label();
}
export function lumivy_lens_overlay() {
    if (layer || typeof MutationObserver === 'undefined') return;
    layer = document.createElement('div');
    layer.setAttribute('data-lumivy-lens', '');
    layer.style.cssText = 'position:fixed;inset:0;pointer-events:none;z-index:2147483647;';
    panel = document.createElement('div');
    panel.setAttribute('data-lumivy-lens-panel', '');
    panel.style.cssText = 'position:fixed;right:8px;bottom:8px;font:12px/1.4 ui-monospace,monospace;background:rgba(20,20,20,.85);color:#fff;padding:4px 8px;border-radius:4px;max-width:min(640px,90vw);';
    counts = document.createElement('div');
    doctor = document.createElement('div');
    doctor.setAttribute('data-lumivy-lens-doctor', '');
    doctor.style.cssText = 'white-space:pre-wrap;color:#ffd166;margin-top:4px;';
    panel.append(counts, doctor);
    layer.appendChild(panel);
    document.documentElement.appendChild(layer);
    label();
    new MutationObserver((records) => {
        if (!on) return;
        const seen = new Set();
        let n = 0;
        for (const rec of records) {
            let t = rec.target;
            if (layer.contains(t)) continue;
            n++;
            if (t.nodeType !== 1) t = t.parentElement;
            if (t && !seen.has(t)) {
                seen.add(t);
                flash(t);
            }
        }
        if (!n) return;
        if (fresh) {
            fresh = false;
            burst = 0;
        }
        burst += n;
        total += n;
        label();
    }).observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
    // A new user input starts a new count; updates from timers or fetches
    // add to the current one.
    for (const t of ['pointerdown', 'keydown', 'input']) {
        addEventListener(t, () => { fresh = true; }, true);
    }
    addEventListener('keydown', (e) => {
        if (e.altKey && e.shiftKey && e.code === 'KeyL') {
            on = !on;
            layer.style.display = on ? '' : 'none';
        }
    });
}
")]
extern "C" {
    fn lumivy_lens_overlay();
    fn lumivy_lens_hydration(text: &str);
    fn lumivy_lens_finding(line: &str, text: &str, hint: bool);
}

/// Start Lens Doctor, once. Called before the first mount or hydration.
pub(crate) fn watch() {
    doctor::__watch(|finding| {
        let line = format!(
            "{} {} {}",
            finding.code(),
            finding.origin(),
            finding.message()
        );
        let hint = finding.severity() == doctor::Severity::Hint;
        lumivy_lens_finding(&line, &finding.to_string(), hint);
    });
}

/// Install the overlay once. Called after the first mount or hydration,
/// so the initial render is not counted.
pub(crate) fn install() {
    lumivy_lens_overlay();
    let summary = lumivy_core::lens::hydration_report().summary();
    if !summary.is_empty() {
        lumivy_lens_hydration(&summary);
    }
}
