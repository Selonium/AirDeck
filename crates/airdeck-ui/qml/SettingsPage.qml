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
        splitModeSwitch.checked = (payload.splitMode === "include")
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
            spacing: Kirigami.Units.largeSpacing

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

        Kirigami.FormLayout {
            Layout.fillWidth: true
            wideMode: false

            QQC2.Switch {
                Kirigami.FormData.label: "Kill switch:"
                text: splitModeSwitch.checked
                    ? "Block checked apps unless VPN is connected"
                    : "Block all internet unless VPN is connected"
                checked: !!page.payload.killSwitch
                onToggled: page.command({ cmd: "kill_switch", value: checked })
            }
            ColumnLayout {
                Kirigami.FormData.label: "Split tunnel mode:"
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing / 2

                QQC2.Switch {
                    id: splitModeSwitch
                    text: checked
                        ? "Include mode (VPN only for checked apps)"
                        : "Exclude mode (VPN by default)"
                    checked: page.payload.splitMode === "include"
                    onToggled: page.command({ cmd: "split_mode", value: checked ? "include" : "exclude" })
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    opacity: 0.7
                    font: Kirigami.Theme.smallFont
                    text: splitModeSwitch.checked
                        ? "Everything uses your normal connection except apps checked in Apps."
                        : "Everything uses the VPN except apps checked in Apps."
                }
            }
            QQC2.ComboBox {
                Kirigami.FormData.label: "Protocol:"
                model: ["WireGuard", "OpenVPN"]
                currentIndex: page.payload.protocol === "openvpn" ? 1 : 0
                onActivated: (i) => page.command({ cmd: "protocol", value: i === 1 ? "openvpn" : "wireguard" })
            }

            Kirigami.Separator {
                Kirigami.FormData.isSection: true
                Kirigami.FormData.label: "Browser tab proxy"
            }
            QQC2.Switch {
                Kirigami.FormData.label: "Proxy:"
                text: "Run local SOCKS5 proxy"
                checked: !!page.payload.tabProxyActive
                onToggled: page.command({ cmd: "tab_proxy", value: checked })
            }
            RowLayout {
                Kirigami.FormData.label: "Address:"
                spacing: Kirigami.Units.smallSpacing
                QQC2.Label { text: page.payload.proxyAddr || "127.0.0.1:1080" }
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
                Kirigami.FormData.isSection: true
                Kirigami.FormData.label: "AirVPN account"
            }
            QQC2.TextField {
                id: username
                Kirigami.FormData.label: "Username:"
                placeholderText: "Not your email address"
                text: page.payload.username || ""
            }
            Kirigami.PasswordField {
                id: password
                Kirigami.FormData.label: "Password:"
                placeholderText: page.payload.hasPassword ? "Saved" : ""
            }
            QQC2.Button {
                text: "Save account"
                icon.name: "document-save"
                onClicked: page.command({ cmd: "save_account", username: username.text, password: password.text })
            }
        }
        }
    }
}
