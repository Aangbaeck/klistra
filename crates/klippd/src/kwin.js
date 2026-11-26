// Loaded into KWin by klippd. Reports the active window to the daemon, so
// clips from ignored apps are skipped and terminals get Ctrl+Shift+V, and
// places the klipp popup at the mouse pointer.
// FOLLOW_MOUSE is replaced by the daemon when it loads the script.
const FOLLOW_MOUSE = __FOLLOW_MOUSE__;
const INSTANT_CLOSE = __INSTANT_CLOSE__;

function report(w) {
    if (!w || String(w.resourceClass || "").startsWith("klipp")) {
        return;
    }
    callDBus("se.klipp.Daemon", "/se/klipp/Daemon", "se.klipp.Daemon", "ActiveWindow",
        String(w.resourceClass || ""), String(w.caption || ""));
}

function keepInside(w) {
    const area = workspace.clientArea(KWin.PlacementArea, w);
    const g = w.frameGeometry;
    const x = Math.max(area.x + 8, Math.min(g.x, area.x + area.width - g.width - 8));
    const y = Math.max(area.y + 8, Math.min(g.y, area.y + area.height - g.height - 8));
    if (x != g.x || y != g.y) {
        w.frameGeometry = { x: x, y: y, width: g.width, height: g.height };
    }
}

function place(w) {
    if (!w) {
        return;
    }
    const cls = String(w.resourceClass || "");
    // klipp's windows close without the desktop's closing animation.
    if (INSTANT_CLOSE && (cls == "klipp" || cls == "klipp-settings")) {
        w.skipsCloseAnimation = true;
    }
    if (cls != "klipp") {
        return;
    }
    // When the popup grows (the format list widens it), keep it on screen.
    w.frameGeometryChanged.connect(function (old) {
        const g = w.frameGeometry;
        if (old && old.width == g.width && old.height == g.height) {
            return;
        }
        keepInside(w);
    });
    w.keepAbove = true;
    w.skipTaskbar = true;
    w.skipSwitcher = true;
    w.skipPager = true;
    if (!FOLLOW_MOUSE) {
        return;
    }
    const c = workspace.cursorPos;
    const g = w.frameGeometry;
    const area = workspace.clientArea(KWin.PlacementArea, w);
    let x = c.x - 24;
    let y = c.y - 24;
    x = Math.max(area.x + 8, Math.min(x, area.x + area.width - g.width - 8));
    y = Math.max(area.y + 8, Math.min(y, area.y + area.height - g.height - 8));
    w.frameGeometry = { x: x, y: y, width: g.width, height: g.height };
}

workspace.windowActivated.connect(report);
workspace.windowAdded.connect(place);
report(workspace.activeWindow);
