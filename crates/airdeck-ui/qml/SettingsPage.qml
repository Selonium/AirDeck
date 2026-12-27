import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

QQC2.ScrollView {
    id: page

    property var payload: ({})
    signal command(var obj)

    property int lastSavedSeq: -1
    onPayloadChanged: {
        killSwitch.checked = !!payload.killSwitch
        splitModeSwitch.checked = (payload.splitMode === "include")
        tabProxySwitch.checked = !!payload.tabProxyActive
        const seq = payload.savedSeq || 0
        if (lastSavedSeq >= 0 && seq !== lastSavedSeq) {
            savedMessage.visible = true
            savedTimer.restart()
            password.text = ""
        }
        lastSavedSeq = seq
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
            Kirigami.InlineMessage {
                id: savedMessage
                Layout.fillWidth: true
                type: Kirigami.MessageType.Positive
                visible: false
                text: "Account saved."
                Timer { id: savedTimer; interval: 2500; onTriggered: savedMessage.visible = false }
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
                text: "AirVPN account"
                font.bold: true
            }

            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Kirigami.Units.smallSpacing
                rowSpacing: Kirigami.Units.smallSpacing

                QQC2.Label { text: "Username:" }
                QQC2.TextField {
                    id: username
                    Layout.fillWidth: true
                    placeholderText: "Not your email address"
                    text: page.payload.username || ""
                }

                QQC2.Label { text: "Password:" }
                Kirigami.PasswordField {
                    id: password
                    Layout.fillWidth: true
                    placeholderText: page.payload.hasPassword ? "Saved" : ""
                }
            }

            QQC2.Button {
                Layout.alignment: Qt.AlignRight
                text: "Save account"
                icon.name: "document-save"
                onClicked: page.command({ cmd: "save_account", username: username.text, password: password.text })
            }
        }
    }
}
