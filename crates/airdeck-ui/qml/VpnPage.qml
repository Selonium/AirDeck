import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigami.delegates as KD

ColumnLayout {
    id: page

    property var status: ({})
    signal command(var obj)
    signal openTab(int index)

    readonly property string phase: status.phase || "disconnected"
    readonly property bool connected: phase === "connected"
    readonly property bool busy: phase === "connecting" || phase === "disconnecting"

    function loadColor(load) {
        if (load < 45) return Kirigami.Theme.positiveTextColor
        if (load < 75) return Kirigami.Theme.neutralTextColor
        return Kirigami.Theme.negativeTextColor
    }

    spacing: Kirigami.Units.largeSpacing

    // Status
    ColumnLayout {
        Layout.fillWidth: true
        Layout.topMargin: Kirigami.Units.largeSpacing
        spacing: Kirigami.Units.smallSpacing

        Item {
            Layout.alignment: Qt.AlignHCenter
            implicitWidth: Kirigami.Units.iconSizes.huge
            implicitHeight: Kirigami.Units.iconSizes.huge

            Kirigami.Icon {
                anchors.fill: parent
                visible: !page.busy
                source: page.connected ? "security-high" : "security-low"
            }
            Kirigami.Icon {
                anchors.fill: parent
                visible: page.busy
                source: "process-working-symbolic"
                smooth: true

                RotationAnimation on rotation {
                    from: 0
                    to: 360
                    duration: 2400
                    loops: Animation.Infinite
                    running: page.busy
                }
            }
        }

        Kirigami.Heading {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            level: 1
            text: ({
                connected: "Connected",
                connecting: "Connecting…",
                disconnecting: "Disconnecting…",
                disconnected: "Unprotected"
            })[page.phase] || "Unprotected"
        }

        QQC2.Label {
            Layout.fillWidth: true
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            opacity: 0.7
            visible: text.length > 0
            text: page.connected ? (page.status.place || "")
                : page.phase === "connecting" ? (page.status.detail || "")
                : page.phase === "disconnected" && !page.status.error ? "Your traffic isn't going through the VPN."
                : ""
        }
    }

    Kirigami.FormLayout {
        Layout.fillWidth: true
        visible: page.connected

        QQC2.Label { Kirigami.FormData.label: "Server:"; text: page.status.server || "" }
        QQC2.Label { Kirigami.FormData.label: "Protocol:"; text: page.status.protocol || "" }
        QQC2.Label {
            Kirigami.FormData.label: "Server load:"
            visible: (page.status.load ?? -1) >= 0
            text: (page.status.load ?? 0) + "%"
            color: page.loadColor(page.status.load ?? 0)
        }
        QQC2.Label {
            Kirigami.FormData.label: "Ping:"
            visible: (page.status.ping ?? -1) >= 0
            text: (page.status.ping ?? 0) + " ms"
        }
        QQC2.Label { Kirigami.FormData.label: "Download:"; text: page.status.down || "" }
        QQC2.Label { Kirigami.FormData.label: "Upload:"; text: page.status.up || "" }
    }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        type: Kirigami.MessageType.Error
        visible: page.phase === "disconnected" && !!page.status.error
        text: page.status.error || ""
        actions: [
            Kirigami.Action {
                text: "Open Account"
                icon.name: "user-identity"
                visible: !!page.status.errorIsAuth
                onTriggered: page.openTab(3)
            }
        ]
    }

    Item { Layout.fillHeight: true }

    QQC2.ToolButton {
        Layout.alignment: Qt.AlignHCenter
        visible: page.status.splitMode === "include" || (page.status.bypassCount || 0) > 0
        icon.name: "applications-all"
        text: {
            const n = page.status.bypassCount || 0
            if (page.status.splitMode === "include") {
                if (n === 0) return "Only selected apps use the VPN (none selected)"
                return n === 1 ? "Only 1 app uses the VPN" : "Only " + n + " apps use the VPN"
            }
            return n === 1 ? "1 app bypasses the VPN" : n + " apps bypass the VPN"
        }
        onClicked: page.openTab(2)
    }

    Kirigami.Separator { Layout.fillWidth: true }

    QQC2.ItemDelegate {
        Layout.fillWidth: true
        enabled: !page.busy
        onClicked: page.openTab(1)

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing
            KD.IconTitleSubtitle {
                Layout.fillWidth: true
                icon.name: "globe"
                title: page.status.locTitle || "Automatic"
                subtitle: page.status.locDetail || ""
            }
            Kirigami.Icon {
                source: "go-next"
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }
        }
    }

    QQC2.Button {
        Layout.fillWidth: true
        enabled: page.phase !== "disconnecting"
        highlighted: page.phase === "disconnected"
        icon.name: page.connected ? "network-disconnect"
            : page.phase === "connecting" ? "dialog-cancel"
            : "network-connect"
        text: page.connected ? "Disconnect"
            : page.phase === "connecting" ? "Cancel"
            : page.phase === "disconnecting" ? "Disconnecting…"
            : "Connect"
        onClicked: page.command({ cmd: page.phase === "disconnected" ? "connect" : "disconnect" })
    }
}
