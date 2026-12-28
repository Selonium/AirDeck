import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

QQC2.ScrollView {
    id: page

    property var payload: ({})
    signal command(var obj)

    property int lastDiagnosticsSeq: -1

    function healthColor(level) {
        if (level === "ok") return Kirigami.Theme.positiveTextColor
        if (level === "warn") return Kirigami.Theme.neutralTextColor
        return Kirigami.Theme.negativeTextColor
    }

    onPayloadChanged: {
        killSwitch.checked = !!payload.killSwitch
        splitModeSwitch.checked = (payload.splitMode === "include")
        startOnBootSwitch.checked = !!payload.startOnBoot
        connectOnBootSwitch.checked = !!payload.connectOnBoot
        tabProxySwitch.checked = !!payload.tabProxyActive

        const seq = payload.diagnosticsSeq || 0
        if (lastDiagnosticsSeq >= 0 && seq !== lastDiagnosticsSeq && payload.diagnosticsReport) {
            diagClip.text = payload.diagnosticsReport
            diagClip.selectAll()
            diagClip.copy()
            diagCopiedMessage.visible = true
            diagCopiedTimer.restart()
        }
        lastDiagnosticsSeq = seq
    }

    clip: true
    QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff
    QQC2.ScrollBar.vertical.policy: QQC2.ScrollBar.AsNeeded

    Flickable {
        id: flick
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        contentWidth: width
        contentHeight: contentCol.implicitHeight + Kirigami.Units.smallSpacing

        ColumnLayout {
            id: contentCol
            width: flick.width
            spacing: Kirigami.Units.smallSpacing

            Kirigami.InlineMessage {
                Layout.fillWidth: true
                type: Kirigami.MessageType.Error
                visible: !!page.payload.error
                text: page.payload.error || ""
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2

                QQC2.Switch {
                    id: killSwitch
                    text: "Kill switch"
                    checked: !!page.payload.killSwitch
                    onToggled: page.command({ cmd: "kill_switch", value: checked })
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    opacity: 0.7
                    font: Kirigami.Theme.smallFont
                    text: splitModeSwitch.checked
                        ? "Block checked apps unless VPN is connected."
                        : "Block all internet unless VPN is connected."
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2

                QQC2.Switch {
                    id: splitModeSwitch
                    text: checked
                        ? "Split tunnel: Include mode"
                        : "Split tunnel: Exclude mode"
                    checked: page.payload.splitMode === "include"
                    onToggled: page.command({ cmd: "split_mode", value: checked ? "include" : "exclude" })
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    opacity: 0.7
                    font: Kirigami.Theme.smallFont
                    text: splitModeSwitch.checked
                        ? "Normal connection by default. Only checked apps use the VPN."
                        : "VPN by default. Checked apps bypass the VPN."
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label { text: "Protocol:" }
                Item { Layout.fillWidth: true }
                QQC2.ComboBox {
                    model: ["WireGuard", "OpenVPN"]
                    currentIndex: page.payload.protocol === "openvpn" ? 1 : 0
                    onActivated: (i) => page.command({ cmd: "protocol", value: i === 1 ? "openvpn" : "wireguard" })
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
                Layout.topMargin: Kirigami.Units.smallSpacing
                Layout.bottomMargin: Kirigami.Units.smallSpacing
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2

                QQC2.Switch {
                    id: startOnBootSwitch
                    text: "Start on boot"
                    checked: !!page.payload.startOnBoot
                    onToggled: page.command({ cmd: "start_on_boot", value: checked })
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    opacity: 0.7
                    font: Kirigami.Theme.smallFont
                    text: "Launch AirDeck in the system tray at login."
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                spacing: 2

                QQC2.Switch {
                    id: connectOnBootSwitch
                    text: "Connect on boot"
                    checked: !!page.payload.connectOnBoot
                    onToggled: page.command({ cmd: "connect_on_boot", value: checked })
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    opacity: 0.7
                    font: Kirigami.Theme.smallFont
                    text: "Automatically connect to your preferred location on startup."
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
                Layout.topMargin: Kirigami.Units.smallSpacing
                Layout.bottomMargin: Kirigami.Units.smallSpacing
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                QQC2.Switch {
                    id: tabProxySwitch
                    text: "Tab SOCKS5 proxy"
                    checked: !!page.payload.tabProxyActive
                    onToggled: page.command({ cmd: "tab_proxy", value: checked })
                }
                Item { Layout.fillWidth: true }
                QQC2.Label {
                    text: page.payload.proxyAddr || "127.0.0.1:1080"
                    opacity: 0.75
                    font: Kirigami.Theme.smallFont
                }
                QQC2.ToolButton {
                    icon.name: "edit-copy"
                    display: QQC2.AbstractButton.IconOnly
                    text: "Copy address"
                    TextEdit { id: clip; visible: false }
                    onClicked: {
                        clip.text = page.payload.proxyAddr || "127.0.0.1:1080"
                        clip.selectAll()
                        clip.copy()
                    }
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }

            Kirigami.Separator {
                Layout.fillWidth: true
                Layout.topMargin: Kirigami.Units.smallSpacing
                Layout.bottomMargin: Kirigami.Units.smallSpacing
            }

            QQC2.Label {
                text: "Diagnostics"
                font.bold: true
            }

            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Kirigami.Units.largeSpacing
                rowSpacing: 3

                QQC2.Label { text: "Bluetit:"; opacity: 0.75 }
                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    text: page.payload.health?.bluetit?.detail || "Checking…"
                    color: page.payload.health?.bluetit ? page.healthColor(page.payload.health.bluetit.level) : Kirigami.Theme.textColor
                }

                QQC2.Label { text: "Split helper:"; opacity: 0.75 }
                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    text: page.payload.health?.helper?.detail || "Checking…"
                    color: page.payload.health?.helper ? page.healthColor(page.payload.health.helper.level) : Kirigami.Theme.textColor
                }

                QQC2.Label { text: "D-Bus / airvpn:"; opacity: 0.75 }
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    text: page.payload.health?.dbusGroup?.detail || "Checking…"
                    color: page.payload.health?.dbusGroup ? page.healthColor(page.payload.health.dbusGroup.level) : Kirigami.Theme.textColor
                }
            }

            Kirigami.InlineMessage {
                id: diagCopiedMessage
                Layout.fillWidth: true
                type: Kirigami.MessageType.Positive
                visible: false
                text: "Diagnostic report copied (credentials & IPs redacted)."
                Timer { id: diagCopiedTimer; interval: 3000; onTriggered: diagCopiedMessage.visible = false }
            }

            RowLayout {
                Layout.fillWidth: true
                QQC2.Button {
                    icon.name: "edit-copy"
                    enabled: !page.payload.diagnosticsLoading
                    text: page.payload.diagnosticsLoading ? "Collecting…" : "Copy diagnostic report"
                    TextEdit { id: diagClip; visible: false }
                    onClicked: page.command({ cmd: "copy_diagnostics" })
                }
                Item { Layout.fillWidth: true }
            }
        }
    }
}
