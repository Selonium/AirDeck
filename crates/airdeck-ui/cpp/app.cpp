#include "app.h"

#include <QApplication>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QIcon>
#include <QImage>
#include <QLibraryInfo>
#include <QPainter>
#include <QPalette>
#include <QPoint>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QRect>
#include <QScreen>
#include <QStringList>
#include <QStyle>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <vector>

#include <xcb/xcb.h>

namespace {

QPoint s_lockedPos;
bool s_hasLockedPos = false;
bool s_placing = false;
QQuickWindow *s_lockedWin = nullptr;

// True when the KDE desktop Qt Quick Controls style (qqc2-desktop-style) is installed.
// It draws every control through the active QStyle (Breeze, Kvantum, Fusion, ...) and the
// user's colour scheme, so the app looks native on Plasma and stays themable elsewhere.
bool desktopStyleAvailable()
{
    const QStringList roots = {
        QLibraryInfo::path(QLibraryInfo::QmlImportsPath),
        QStringLiteral("/usr/lib/qt6/qml"),
        QStringLiteral("/usr/lib/x86_64-linux-gnu/qt6/qml"),
        QStringLiteral("/usr/lib/aarch64-linux-gnu/qt6/qml"),
        QStringLiteral("/usr/lib/arm-linux-gnueabihf/qt6/qml"),
        QStringLiteral("/usr/lib/riscv64-linux-gnu/qt6/qml"),
        QStringLiteral("/usr/lib/powerpc64le-linux-gnu/qt6/qml"),
        QStringLiteral("/usr/lib64/qt6/qml"),
    };
    for (const QString &root : roots) {
        if (QDir(root + QStringLiteral("/org/kde/desktop")).exists()) {
            return true;
        }
    }
    return false;
}

xcb_atom_t internAtom(xcb_connection_t *conn, const char *name)
{
    xcb_intern_atom_cookie_t cookie = xcb_intern_atom(conn, 0, static_cast<std::uint16_t>(std::strlen(name)), name);
    xcb_intern_atom_reply_t *reply = xcb_intern_atom_reply(conn, cookie, nullptr);
    if (!reply) {
        return XCB_ATOM_NONE;
    }
    const xcb_atom_t atom = reply->atom;
    std::free(reply);
    return atom;
}

xcb_pixmap_t createArgbPixmap(xcb_connection_t *conn, xcb_window_t root, const QImage &src)
{
    const QImage img = src.convertToFormat(QImage::Format_ARGB32_Premultiplied);
    const std::uint16_t w = static_cast<std::uint16_t>(img.width());
    const std::uint16_t h = static_cast<std::uint16_t>(img.height());
    xcb_pixmap_t pix = xcb_generate_id(conn);
    xcb_create_pixmap(conn, 32, pix, root, w, h);

    xcb_gcontext_t gc = xcb_generate_id(conn);
    xcb_create_gc(conn, gc, pix, 0, nullptr);

    // Upload row-by-row so non-contiguous QImage stride never corrupts pixels.
    if (img.bytesPerLine() == w * 4) {
        xcb_put_image(conn,
                      XCB_IMAGE_FORMAT_Z_PIXMAP,
                      pix,
                      gc,
                      w,
                      h,
                      0,
                      0,
                      0,
                      32,
                      static_cast<std::uint32_t>(w * h * 4),
                      img.constBits());
    } else {
        std::vector<std::uint8_t> packed(static_cast<std::size_t>(w) * h * 4);
        for (int y = 0; y < h; ++y) {
            std::memcpy(packed.data() + static_cast<std::size_t>(y) * w * 4,
                        img.constScanLine(y),
                        static_cast<std::size_t>(w) * 4);
        }
        xcb_put_image(conn,
                      XCB_IMAGE_FORMAT_Z_PIXMAP,
                      pix,
                      gc,
                      w,
                      h,
                      0,
                      0,
                      0,
                      32,
                      static_cast<std::uint32_t>(packed.size()),
                      packed.data());
    }

    xcb_free_gc(conn, gc);
    return pix;
}

// Builds a soft 9-slice drop shadow image and uploads its 8 outer tiles for _KDE_NET_WM_SHADOW.
void installKdeShadow(xcb_connection_t *conn, xcb_window_t root, xcb_window_t win)
{
    static std::array<xcb_pixmap_t, 8> s_pixmaps{};
    static bool s_created = false;

    constexpr std::uint32_t padTop = 14;
    constexpr std::uint32_t padRight = 16;
    constexpr std::uint32_t padBottom = 18;
    constexpr std::uint32_t padLeft = 16;
    constexpr int core = 32;
    constexpr int radius = 8;

    if (!s_created) {
        const int totalW = static_cast<int>(padLeft) + core + static_cast<int>(padRight);
        const int totalH = static_cast<int>(padTop) + core + static_cast<int>(padBottom);
        const int yOffset = 2;

        QImage sheet(totalW, totalH, QImage::Format_ARGB32_Premultiplied);
        sheet.fill(Qt::transparent);

        QPainter p(&sheet);
        p.setRenderHint(QPainter::Antialiasing, true);
        p.setPen(Qt::NoPen);

        // Layered rounded rects produce a smooth Gaussian-like falloff without extra deps.
        constexpr int steps = 16;
        for (int i = steps; i >= 1; --i) {
            const qreal t = static_cast<qreal>(i) / static_cast<qreal>(steps);
            const qreal spread = t * 14.0;
            const qreal alpha = 0.045 * (1.0 - t) * (1.0 - t) + 0.008;
            QRectF r(padLeft - spread,
                     padTop + yOffset - spread,
                     core + 2.0 * spread,
                     core + 2.0 * spread);
            p.setBrush(QColor(0, 0, 0, std::clamp(static_cast<int>(std::lround(alpha * 255.0)), 1, 255)));
            p.drawRoundedRect(r, radius + spread * 0.65, radius + spread * 0.65);
        }

        // Clear the window interior so only the exterior shadow ring remains.
        p.setCompositionMode(QPainter::CompositionMode_Clear);
        p.setBrush(Qt::transparent);
        p.drawRoundedRect(QRectF(padLeft, padTop, core, core), radius, radius);
        p.end();

        // Order required by _KDE_NET_WM_SHADOW:
        // top, top-right, right, bottom-right, bottom, bottom-left, left, top-left.
        const std::array<QRect, 8> slices = {{
            QRect(padLeft, 0, core, padTop),
            QRect(padLeft + core, 0, padRight, padTop),
            QRect(padLeft + core, padTop, padRight, core),
            QRect(padLeft + core, padTop + core, padRight, padBottom),
            QRect(padLeft, padTop + core, core, padBottom),
            QRect(0, padTop + core, padLeft, padBottom),
            QRect(0, padTop, padLeft, core),
            QRect(0, 0, padLeft, padTop),
        }};

        for (std::size_t i = 0; i < slices.size(); ++i) {
            s_pixmaps[i] = createArgbPixmap(conn, root, sheet.copy(slices[i]));
        }
        s_created = true;
    }

    const xcb_atom_t shadowAtom = internAtom(conn, "_KDE_NET_WM_SHADOW");
    if (shadowAtom == XCB_ATOM_NONE) {
        return;
    }

    const std::array<std::uint32_t, 12> data = {{
        s_pixmaps[0], s_pixmaps[1], s_pixmaps[2], s_pixmaps[3],
        s_pixmaps[4], s_pixmaps[5], s_pixmaps[6], s_pixmaps[7],
        padTop, padRight, padBottom, padLeft,
    }};
    xcb_change_property(conn,
                        XCB_PROP_MODE_REPLACE,
                        win,
                        shadowAtom,
                        XCB_ATOM_CARDINAL,
                        32,
                        static_cast<std::uint32_t>(data.size()),
                        data.data());
}

void sendWmStateAdd(xcb_connection_t *conn, xcb_window_t root, xcb_window_t win, xcb_atom_t netWmState, xcb_atom_t stateAtom)
{
    if (netWmState == XCB_ATOM_NONE || stateAtom == XCB_ATOM_NONE) {
        return;
    }
    xcb_client_message_event_t ev{};
    ev.response_type = XCB_CLIENT_MESSAGE;
    ev.format = 32;
    ev.window = win;
    ev.type = netWmState;
    ev.data.data32[0] = 1; // _NET_WM_STATE_ADD
    ev.data.data32[1] = stateAtom;
    ev.data.data32[2] = XCB_ATOM_NONE;
    ev.data.data32[3] = 1; // source indication: normal application
    ev.data.data32[4] = 0;

    xcb_send_event(conn,
                   0,
                   root,
                   XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY,
                   reinterpret_cast<const char *>(&ev));
}

void configureX11Window(QQuickWindow *win)
{
    if (QGuiApplication::platformName() != QLatin1String("xcb")) {
        return;
    }
    const WId wid = win->winId();
    if (!wid) {
        return;
    }

    auto *x11 = qApp->nativeInterface<QNativeInterface::QX11Application>();
    if (!x11) {
        return;
    }
    xcb_connection_t *conn = x11->connection();
    if (!conn) {
        return;
    }

    const xcb_setup_t *setup = xcb_get_setup(conn);
    const xcb_screen_iterator_t iter = xcb_setup_roots_iterator(setup);
    if (!iter.rem || !iter.data) {
        return;
    }
    const xcb_window_t root = iter.data->root;
    const xcb_window_t xwin = static_cast<xcb_window_t>(wid);

    const xcb_atom_t netWmState = internAtom(conn, "_NET_WM_STATE");
    const std::array<xcb_atom_t, 3> states = {{
        internAtom(conn, "_NET_WM_STATE_SKIP_TASKBAR"),
        internAtom(conn, "_NET_WM_STATE_SKIP_PAGER"),
        internAtom(conn, "_NET_WM_STATE_ABOVE"),
    }};
    if (win->isVisible()) {
        // EWMH requires ClientMessage for _NET_WM_STATE updates on mapped windows.
        for (xcb_atom_t st : states) {
            sendWmStateAdd(conn, root, xwin, netWmState, st);
        }
    } else if (netWmState != XCB_ATOM_NONE) {
        xcb_change_property(conn,
                            XCB_PROP_MODE_REPLACE,
                            xwin,
                            netWmState,
                            XCB_ATOM_ATOM,
                            32,
                            static_cast<std::uint32_t>(states.size()),
                            states.data());
    }

    const xcb_atom_t motifAtom = internAtom(conn, "_MOTIF_WM_HINTS");
    if (motifAtom != XCB_ATOM_NONE) {
        // MWM_HINTS_FUNCTIONS | MWM_HINTS_DECORATIONS (0x3); only MWM_FUNC_CLOSE (0x20),
        // disabling move/resize while keeping frameless decorations (0).
        const std::array<std::uint32_t, 5> hints = {{0x3, 0x20, 0x0, 0x0, 0x0}};
        xcb_change_property(conn,
                            XCB_PROP_MODE_REPLACE,
                            xwin,
                            motifAtom,
                            motifAtom,
                            32,
                            static_cast<std::uint32_t>(hints.size()),
                            hints.data());
    }

    static WId s_shadowed = 0;
    if (s_shadowed != wid) {
        s_shadowed = wid;
        if (!airdeck_is_translucent_theme()) {
            installKdeShadow(conn, root, xwin);
        }
    }

    xcb_flush(conn);
}

QQuickWindow *findMainWindow()
{
    for (QWindow *w : QGuiApplication::topLevelWindows()) {
        if (auto *qw = qobject_cast<QQuickWindow *>(w)) {
            return qw;
        }
    }
    return nullptr;
}

// Queries _NET_WORKAREA directly from the X11 root window because Qt's per-screen
// availableGeometry() can return the full monitor rect on multi-monitor XWayland.
QRect readX11Workarea()
{
    if (QGuiApplication::platformName() != QLatin1String("xcb") || !qApp) {
        return {};
    }
    auto *x11 = qApp->nativeInterface<QNativeInterface::QX11Application>();
    if (!x11) {
        return {};
    }
    xcb_connection_t *conn = x11->connection();
    if (!conn) {
        return {};
    }
    const xcb_setup_t *setup = xcb_get_setup(conn);
    const xcb_screen_iterator_t iter = xcb_setup_roots_iterator(setup);
    if (!iter.rem || !iter.data) {
        return {};
    }
    const xcb_atom_t atom = internAtom(conn, "_NET_WORKAREA");
    if (atom == XCB_ATOM_NONE) {
        return {};
    }
    xcb_get_property_cookie_t cookie = xcb_get_property(conn, 0, iter.data->root, atom, XCB_ATOM_CARDINAL, 0, 4);
    xcb_get_property_reply_t *reply = xcb_get_property_reply(conn, cookie, nullptr);
    if (!reply) {
        return {};
    }
    QRect rect;
    if (reply->type == XCB_ATOM_CARDINAL && reply->format == 32 && xcb_get_property_value_length(reply) >= 16) {
        const auto *vals = static_cast<const std::uint32_t *>(xcb_get_property_value(reply));
        if (vals[2] > 0 && vals[3] > 0) {
            rect = QRect(static_cast<int>(vals[0]),
                         static_cast<int>(vals[1]),
                         static_cast<int>(vals[2]),
                         static_cast<int>(vals[3]));
        }
    }
    std::free(reply);
    return rect;
}

// Detects whether KDE Plasma has a floating panel configured (plasmashellrc).
// Floating panels sit ~8px further inward than the strut reported in _NET_WORKAREA.
bool plasmaHasFloatingPanel()
{
    QString cfgDir = qEnvironmentVariable("XDG_CONFIG_HOME");
    if (cfgDir.isEmpty()) {
        cfgDir = QDir::homePath() + QStringLiteral("/.config");
    }
    QFile f(cfgDir + QStringLiteral("/plasmashellrc"));
    if (!f.open(QIODevice::ReadOnly | QIODevice::Text)) {
        return false;
    }
    bool inPanel = false;
    while (!f.atEnd()) {
        const QByteArray line = f.readLine().trimmed();
        if (line.startsWith('[')) {
            inPanel = line.startsWith("[PlasmaViews][Panel ");
            continue;
        }
        if (inPanel && line.startsWith("floating=")) {
            const QByteArray val = line.mid(9).trimmed().toLower();
            if (val == "1" || val == "true") {
                return true;
            }
        }
    }
    return false;
}

} // namespace

std::int32_t airdeck_run()
{
    static int argc = 1;
    static char arg0[] = "airdeck";
    static char *argv[] = {arg0, nullptr};

    QApplication::setApplicationName(QStringLiteral("AirDeck"));
    QApplication::setOrganizationName(QStringLiteral("AirDeck"));
    QApplication::setDesktopFileName(QStringLiteral("airdeck"));

    QApplication app(argc, argv);
    app.setProperty("_kde_no_window_grab", true);
    app.setQuitOnLastWindowClosed(false);
    app.setWindowIcon(QIcon::fromTheme(QStringLiteral("network-vpn")));

    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) {
        QQuickStyle::setStyle(desktopStyleAvailable() ? QStringLiteral("org.kde.desktop")
                                                      : QStringLiteral("Fusion"));
    }

    QQuickWindow::setDefaultAlphaBuffer(true);

    QQmlApplicationEngine engine;
    engine.loadFromModule("org.airdeck.app", "Main");
    if (engine.rootObjects().isEmpty()) {
        return 1;
    }
    return app.exec();
}

bool airdeck_is_translucent_theme()
{
    if (!qApp) {
        return false;
    }
    if (QApplication::palette().color(QPalette::Window).alpha() < 250) {
        return true;
    }
    if (QStyle *style = QApplication::style()) {
        if (style->objectName().compare(QStringLiteral("glass"), Qt::CaseInsensitive) == 0) {
            return true;
        }
    }
    return false;
}

void airdeck_place_at_tray(std::int32_t ax, std::int32_t ay, std::int32_t card_w, std::int32_t card_h)
{
    QQuickWindow *win = findMainWindow();
    if (!win) {
        return;
    }

    QScreen *screen = nullptr;
    if (ax > 0 || ay > 0) {
        screen = QGuiApplication::screenAt(QPoint(ax, ay));
    }
    if (!screen) {
        screen = QGuiApplication::primaryScreen();
    }
    if (!screen && !QGuiApplication::screens().isEmpty()) {
        screen = QGuiApplication::screens().first();
    }
    if (!screen) {
        return;
    }

    const QRect full = screen->geometry();
    QRect avail = screen->availableGeometry().intersected(full);
    const QRect workarea = readX11Workarea();
    if (!workarea.isEmpty()) {
        const QRect waScreen = workarea.intersected(full);
        if (!waScreen.isEmpty()) {
            avail = avail.isEmpty() ? waScreen : avail.intersected(waScreen);
        }
    }
    if (avail.isEmpty()) {
        avail = full;
    }

    constexpr int margin = 8;
    const bool panelOnTop = (ay > 0)
        ? ((ay - full.y()) < full.height() / 2)
        : ((avail.top() - full.top()) > (full.bottom() - avail.bottom()));

    int posX = avail.right() - card_w - margin + 1;
    if (ax > 0 && full.contains(ax, std::clamp(ay, full.top(), full.bottom()))) {
        const int minX = avail.left() + margin;
        const int maxX = std::max(minX, avail.right() - card_w - margin + 1);
        posX = std::clamp(ax - card_w / 2, minX, maxX);
    }

    const bool floatingPanel = plasmaHasFloatingPanel();
    const int floatPad = floatingPanel ? 8 : 0;
    const int edgeGap = floatingPanel ? 6 : 4;

    int posY = 0;
    if (panelOnTop) {
        int panelBottom = avail.top() + floatPad;
        if (ay > 0 && ay < full.top() + full.height() / 2 && ay > panelBottom) {
            panelBottom = ay;
        }
        posY = std::min(avail.bottom() - card_h - 4 + 1, panelBottom + edgeGap);
    } else {
        int panelTop = avail.bottom() + 1 - floatPad;
        if (ay > full.top() + full.height() / 2 && ay < panelTop) {
            panelTop = ay;
        }
        posY = std::max(avail.top() + 4, panelTop - card_h - edgeGap);
    }

    win->setProperty("_kde_no_window_grab", true);
    if (s_lockedWin != win) {
        s_lockedWin = win;
        auto enforce = [win]() {
            if (s_placing || !s_hasLockedPos || !win->isVisible()) {
                return;
            }
            if (win->position() != s_lockedPos) {
                s_placing = true;
                win->setPosition(s_lockedPos);
                s_placing = false;
            }
        };
        QObject::connect(win, &QWindow::xChanged, win, enforce);
        QObject::connect(win, &QWindow::yChanged, win, enforce);
    }

    s_placing = true;
    s_lockedPos = QPoint(posX, posY);
    s_hasLockedPos = true;
    win->setScreen(screen);
    win->setPosition(posX, posY);
    s_placing = false;
    configureX11Window(win);
}
