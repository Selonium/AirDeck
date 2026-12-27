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

    readonly property int cardWidth: Kirigami.Units.gridUnit * 27
    readonly property int cardHeight: Kirigami.Units.gridUnit * 31
    readonly property int popupRadius: Kirigami.Units.cornerRadius > 0 ? Kirigami.Units.cornerRadius + 3 : 0
    readonly property bool translucentTheme: Kirigami.Theme.backgroundColor.a < 0.99 || backend.isTranslucentTheme()

    title: "AirDeck"
    width: cardWidth
    height: cardHeight
    minimumWidth: cardWidth
    maximumWidth: cardWidth
    minimumHeight: cardHeight
    maximumHeight: cardHeight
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
    readonly property var account: parse(backend.accountJson)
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

    // Native TabButton background/indicator with a centered icon+label row so every
    // tab has identical icon-to-text spacing regardless of the active QStyle.
    component NavTab: QQC2.TabButton {
        id: navTab
        required property string label
        required property string iconName
        readonly property real naturalWidth: labelRow.implicitWidth + Kirigami.Units.largeSpacing * 2

        Accessible.name: label
        padding: 0

        contentItem: Item {
            RowLayout {
                id: labelRow
                anchors.centerIn: parent
                spacing: 6
                opacity: navTab.checked || navTab.hovered ? 1.0 : 0.8

                Kirigami.Icon {
                    source: navTab.iconName
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: Kirigami.Units.iconSizes.small
                    Layout.alignment: Qt.AlignVCenter
                }
                QQC2.Label {
                    text: navTab.label
                    Layout.alignment: Qt.AlignVCenter
                }
            }
        }
    }

    Rectangle {
        id: frame
        anchors.fill: parent

        Kirigami.Theme.colorSet: Kirigami.Theme.Window
        Kirigami.Theme.inherit: false
        color: Kirigami.Theme.backgroundColor
        radius: root.translucentTheme ? 0 : root.popupRadius

        // Absorb empty-area clicks so styles like Breeze/Glass cannot start a window drag.
        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.LeftButton | Qt.MiddleButton
            onPressed: (mouse) => { mouse.accepted = true }
        }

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
                    onCurrentIndexChanged: root.send({ cmd: "tab", value: ["vpn", "locations", "apps", "account", "settings"][currentIndex] })

                    readonly property real totalNatural: tabVpn.naturalWidth + tabLocations.naturalWidth + tabApps.naturalWidth + tabAccount.naturalWidth + tabSettings.naturalWidth
                    readonly property real extraPerTab: Math.max(0, root.cardWidth - totalNatural) / 5

                    NavTab {
                        id: tabVpn
                        label: "VPN"
                        iconName: "network-vpn"
                        width: Math.round(naturalWidth + tabs.extraPerTab)
                    }
                    NavTab {
                        id: tabLocations
                        label: "Locations"
                        iconName: "globe"
                        width: Math.round(naturalWidth + tabs.extraPerTab)
                    }
                    NavTab {
                        id: tabApps
                        label: (root.status.bypassCount || 0) > 0 ? "Apps (" + root.status.bypassCount + ")" : "Apps"
                        iconName: "applications-all"
                        width: Math.round(naturalWidth + tabs.extraPerTab)
                    }
                    NavTab {
                        id: tabAccount
                        label: "Account"
                        iconName: "user-identity"
                        width: Math.round(naturalWidth + tabs.extraPerTab)
                    }
                    NavTab {
                        id: tabSettings
                        label: "Settings"
                        iconName: "configure"
                        width: Math.max(naturalWidth, root.cardWidth - tabVpn.width - tabLocations.width - tabApps.width - tabAccount.width)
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
                    AccountPage {
                        payload: root.account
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
