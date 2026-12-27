import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Effects
import QtQuick.Layouts
import QtQuick.Window
import org.kde.kirigami as Kirigami
import org.airdeck.app

// Tray popover. Every control is a stock Qt Quick Controls / Kirigami component, so the
// active Plasma style, colour scheme, fonts and icon theme are applied automatically.
QQC2.ApplicationWindow {
    id: root

    readonly property int cardWidth: Kirigami.Units.gridUnit * 26
    readonly property int cardHeight: Kirigami.Units.gridUnit * 31
    readonly property int popupRadius: Kirigami.Units.cornerRadius > 0 ? Kirigami.Units.cornerRadius + 3 : 0
    readonly property bool translucentTheme: Kirigami.Theme.backgroundColor.a < 0.99 || backend.isTranslucentTheme()

    title: "AirDeck"
    width: cardWidth
    height: cardHeight
    visible: false
    color: "transparent"
    background: Item {}
    flags: Qt.Tool | Qt.FramelessWindowHint | Qt.WindowStaysOnTopHint

    Backend { id: backend }

    function parse(s) {
        try { return s ? JSON.parse(s) : ({}) } catch (e) { return ({}) }
    }
    function send(obj) { backend.send(JSON.stringify(obj)) }

    readonly property var status: parse(backend.statusJson)
    readonly property var locations: parse(backend.locationsJson)
    readonly property var apps: parse(backend.appsJson)
    readonly property var settings: parse(backend.settingsJson)
    readonly property var popup: parse(backend.popupJson)

    property double hiddenAt: 0
    property int lastSeq: 0

    function showPopover() {
        const ax = popup.ax !== undefined ? popup.ax : -1
        const ay = popup.ay !== undefined ? popup.ay : -1
        backend.placeAtTray(ax, ay, cardWidth, cardHeight)
        show()
        backend.placeAtTray(ax, ay, cardWidth, cardHeight)
        raise()
        requestActivate()
    }

    function hidePopover() {
        hiddenAt = Date.now()
        hide()
    }

    onPopupChanged: {
        if (lastSeq === 0 && popup.initialTab !== undefined && popup.initialTab >= 0) {
            tabs.currentIndex = popup.initialTab
        }
        const seq = popup.seq || 0
        if (seq === lastSeq) return
        lastSeq = seq
        if (popup.forceShow) {
            if (popup.initialTab !== undefined && popup.initialTab >= 0) {
                tabs.currentIndex = popup.initialTab
            }
            showPopover()
        } else if (visible) {
            hidePopover()
        } else if (Date.now() - hiddenAt > 400) {
            // (Clicking the tray icon steals focus and hides us first; don't reopen in that case.)
            showPopover()
        }
    }

    onActiveChanged: if (!active && visible) hidePopover()
    onVisibleChanged: send({ cmd: "window_visible", value: visible })

    Shortcut {
        sequence: "Esc"
        onActivated: root.hidePopover()
    }

    Rectangle {
        id: frame
        anchors.fill: parent

        Kirigami.Theme.colorSet: Kirigami.Theme.Window
        Kirigami.Theme.inherit: false
        color: Kirigami.Theme.backgroundColor
        radius: root.translucentTheme ? 0 : root.popupRadius

        Rectangle {
            id: clipMask
            anchors.fill: parent
            radius: frame.radius
            visible: false
            layer.enabled: !root.translucentTheme
        }

        Item {
            anchors.fill: parent
            layer.enabled: !root.translucentTheme
            layer.smooth: true
            layer.effect: MultiEffect {
                maskEnabled: true
                maskSource: clipMask
                maskThresholdMin: 0.5
                maskSpreadAtMin: 1.0
            }

            ColumnLayout {
                anchors.fill: parent
                spacing: 0

                QQC2.TabBar {
                    id: tabs
                    Layout.fillWidth: true
                    position: QQC2.TabBar.Header
                    onCurrentIndexChanged: root.send({ cmd: "tab", value: ["vpn", "locations", "apps", "settings"][currentIndex] })

                    readonly property real totalImplicit: tabVpn.implicitWidth + tabLocations.implicitWidth + tabApps.implicitWidth + tabSettings.implicitWidth
                    readonly property real extraPerTab: Math.max(0, root.cardWidth - totalImplicit) / 4

                    QQC2.TabButton {
                        id: tabVpn
                        text: "VPN"
                        icon.name: "network-vpn"
                        width: Math.round(implicitWidth + tabs.extraPerTab)
                    }
                    QQC2.TabButton {
                        id: tabLocations
                        text: "Locations"
                        icon.name: "globe"
                        width: Math.round(implicitWidth + tabs.extraPerTab)
                    }
                    QQC2.TabButton {
                        id: tabApps
                        text: (root.status.bypassCount || 0) > 0 ? "Apps (" + root.status.bypassCount + ")" : "Apps"
                        icon.name: "applications-all"
                        width: Math.round(implicitWidth + tabs.extraPerTab)
                    }
                    QQC2.TabButton {
                        id: tabSettings
                        text: "Settings"
                        icon.name: "configure"
                        width: Math.max(implicitWidth, root.cardWidth - tabVpn.width - tabLocations.width - tabApps.width)
                    }
                }

                StackLayout {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    Layout.margins: Kirigami.Units.largeSpacing
                    currentIndex: tabs.currentIndex

                    VpnPage {
                        status: root.status
                        onCommand: (obj) => root.send(obj)
                        onOpenTab: (index) => tabs.currentIndex = index
                    }
                    LocationsPage {
                        payload: root.locations
                        onCommand: (obj) => { root.send(obj); if (obj.cmd === "pick") tabs.currentIndex = 0 }
                    }
                    AppsPage {
                        payload: root.apps
                        onCommand: (obj) => root.send(obj)
                    }
                    SettingsPage {
                        payload: root.settings
                        onCommand: (obj) => root.send(obj)
                    }
                }
            }
        }

        // Crisp 1px Breeze outline matching Kirigami.Dialog on opaque themes.
        // Translucent/glass compositor themes draw their own outer border/shadow.
        Rectangle {
            anchors.fill: parent
            z: 10
            visible: !root.translucentTheme
            radius: frame.radius
            color: "transparent"
            border.width: 1
            border.color: Kirigami.ColorUtils.linearInterpolation(Kirigami.Theme.backgroundColor, Kirigami.Theme.textColor, Kirigami.Theme.frameContrast)
        }
    }
}
