// Loaded into KWin by klistrad. Reports the active window to the daemon, so
// clips from ignored apps are skipped and terminals get Ctrl+Shift+V, and
// places the klistra popup at the mouse pointer.
// FOLLOW_MOUSE is replaced by the daemon when it loads the script.
const FOLLOW_MOUSE = __FOLLOW_MOUSE__;
const INSTANT_CLOSE = __INSTANT_CLOSE__;

// The last app window that had focus, and the pinned popup's place.
let lastActive = null;
let returnFocus = false;
let pinnedGeometry = null;

function report(w) {
    if (!w) {
        return;
    }
    const cls = String(w.resourceClass || "");
    if (cls.startsWith("klistra")) {
        // A pinned popup back after pasting: the app keeps the focus.
        if (cls == "klistra" && returnFocus && lastActive) {
            returnFocus = false;
            workspace.activeWindow = lastActive;
        }
        return;
    }
    lastActive = w;
    callDBus("se.klistra.Daemon", "/se/klistra/Daemon", "se.klistra.Daemon", "ActiveWindow",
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
    // klistra's windows close without the desktop's closing animation.
    if (INSTANT_CLOSE && (cls == "klistra" || cls == "klistra-settings")) {
        w.skipsCloseAnimation = true;
    }
    if (cls != "klistra") {
        return;
    }
    const pinned = () => String(w.caption || "").indexOf("pinned") >= 0;
    const remember = () => {
        if (pinned()) {
            const g = w.frameGeometry;
            pinnedGeometry = { x: g.x, y: g.y, width: g.width, height: g.height };
        }
    };
    // When the popup grows (the format list widens it), keep it on screen.
    w.frameGeometryChanged.connect(function (old) {
        remember();
        const g = w.frameGeometry;
        if (old && old.width == g.width && old.height == g.height) {
            return;
        }
        keepInside(w);
    });
    w.captionChanged.connect(remember);
    w.keepAbove = true;
    w.skipTaskbar = true;
    w.skipSwitcher = true;
    w.skipPager = true;
    // Pinned: back where it was, and after a paste without taking focus.
    if (pinned()) {
        if (String(w.caption).indexOf("back") >= 0) {
            returnFocus = true;
        }
        if (pinnedGeometry) {
            w.frameGeometry = pinnedGeometry;
            return;
        }
    }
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
