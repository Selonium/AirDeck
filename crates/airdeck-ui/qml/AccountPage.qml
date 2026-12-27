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
        const seq = payload.savedSeq || 0
        if (lastSavedSeq >= 0 && seq !== lastSavedSeq) {
            savedMessage.visible = true
            savedTimer.restart()
            password.text = ""
            apiKey.text = ""
        }
        lastSavedSeq = seq
    }

    function daysColor(days) {
        if (days <= 0) return Kirigami.Theme.negativeTextColor
        if (days <= 14) return Kirigami.Theme.neutralTextColor
        return Kirigami.Theme.positiveTextColor
    }

    function statusText() {
        if (payload.daysLeft === undefined || payload.daysLeft === null || payload.daysLeft < 0) return ""
        if (payload.daysLeft === 0) return "Expired"
        if (payload.daysLeft <= 14) return "Expiring soon"
        return "Active"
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

            // Header
            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Icon {
                    source: "user-identity"
                    implicitWidth: Kirigami.Units.iconSizes.medium
                    implicitHeight: Kirigami.Units.iconSizes.medium
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0

                    Kirigami.Heading {
                        level: 3
                        text: page.payload.username || "Not signed in"
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                    QQC2.Label {
                        visible: page.statusText().length > 0
                        text: page.statusText()
                        font: Kirigami.Theme.smallFont
                        color: page.daysColor(page.payload.daysLeft ?? 0)
                    }
                }
                QQC2.ToolButton {
                    icon.name: "view-refresh"
                    display: QQC2.AbstractButton.IconOnly
                    text: "Refresh account info"
                    enabled: !page.payload.loading
                    onClicked: page.command({ cmd: "refresh_account" })
                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }

            Kirigami.InlineMessage {
                Layout.fillWidth: true
                type: Kirigami.MessageType.Error
                visible: !!page.payload.error
                text: page.payload.error || ""
            }
            Kirigami.InlineMessage {
                Layout.fillWidth: true
                type: Kirigami.MessageType.Warning
                visible: !!page.payload.apiError
                text: page.payload.apiError || ""
            }
            Kirigami.InlineMessage {
                id: savedMessage
                Layout.fillWidth: true
                type: Kirigami.MessageType.Positive
                visible: false
                text: "Account saved."
                Timer { id: savedTimer; interval: 2500; onTriggered: savedMessage.visible = false }
            }

            Kirigami.Separator { Layout.fillWidth: true }

            // Subscription
            QQC2.Label {
                text: "Subscription"
                font.bold: true
            }
            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Kirigami.Units.largeSpacing
                rowSpacing: 3

                QQC2.Label {
                    text: "Days left:"
                    opacity: 0.75
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    font.bold: true
                    color: (page.payload.daysLeft !== undefined && page.payload.daysLeft !== null && page.payload.daysLeft >= 0)
                        ? page.daysColor(page.payload.daysLeft)
                        : Kirigami.Theme.textColor
                    text: page.payload.loading && (page.payload.daysLeft === undefined || page.payload.daysLeft === null || page.payload.daysLeft < 0)
                        ? "Loading…"
                        : (page.payload.daysLeft !== undefined && page.payload.daysLeft !== null && page.payload.daysLeft >= 0)
                            ? page.payload.daysLeft + (page.payload.daysLeft === 1 ? " day" : " days")
                            : "—"
                }

                QQC2.Label {
                    text: "Expires:"
                    opacity: 0.75
                    visible: !!page.payload.expirationDate
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: !!page.payload.expirationDate
                    elide: Text.ElideRight
                    text: page.payload.expirationDate || ""
                }

                QQC2.Label {
                    text: "Plan:"
                    opacity: 0.75
                    visible: page.payload.premium !== null && page.payload.premium !== undefined
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: page.payload.premium !== null && page.payload.premium !== undefined
                    text: page.payload.premium ? "Premium" : "Free"
                }

                QQC2.Label {
                    text: "Member since:"
                    opacity: 0.75
                    visible: !!page.payload.registerDate
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: !!page.payload.registerDate
                    elide: Text.ElideRight
                    text: page.payload.registerDate || ""
                }

                QQC2.Label {
                    text: "Credits:"
                    opacity: 0.75
                    visible: !!page.payload.credits
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: !!page.payload.credits
                    text: page.payload.credits || ""
                }

                QQC2.Label {
                    text: "Device profiles:"
                    opacity: 0.75
                    visible: (page.payload.deviceKeys || []).length > 0
                }
                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    visible: (page.payload.deviceKeys || []).length > 0
                    text: {
                        const keys = page.payload.deviceKeys || []
                        return keys.length + " (" + keys.join(", ") + ")"
                    }
                }
            }

            // Live session (this device)
            Kirigami.Separator {
                Layout.fillWidth: true
                visible: !!page.payload.liveStats
            }
            QQC2.Label {
                text: "This device (live session)"
                font.bold: true
                visible: !!page.payload.liveStats
            }
            GridLayout {
                readonly property var ls: page.payload.liveStats || ({})
                Layout.fillWidth: true
                visible: !!page.payload.liveStats
                columns: 2
                columnSpacing: Kirigami.Units.largeSpacing
                rowSpacing: 3

                QQC2.Label { text: "Profile / Key:"; opacity: 0.75; visible: !!parent.ls.keyName }
                QQC2.Label { Layout.fillWidth: true; elide: Text.ElideRight; visible: !!parent.ls.keyName; text: parent.ls.keyName || "" }

                QQC2.Label { text: "Server:"; opacity: 0.75; visible: !!parent.ls.server }
                QQC2.Label { Layout.fillWidth: true; elide: Text.ElideRight; visible: !!parent.ls.server; text: parent.ls.server || "" }

                QQC2.Label { text: "Uptime:"; opacity: 0.75; visible: !!parent.ls.uptime }
                QQC2.Label { Layout.fillWidth: true; visible: !!parent.ls.uptime; text: parent.ls.uptime || "" }

                QQC2.Label { text: "Transferred:"; opacity: 0.75; visible: !!(parent.ls.transferredIn || parent.ls.transferredOut) }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: !!(parent.ls.transferredIn || parent.ls.transferredOut)
                    text: "↓ " + (parent.ls.transferredIn || "0 B") + "   ↑ " + (parent.ls.transferredOut || "0 B")
                }

                QQC2.Label { text: "Peak speed:"; opacity: 0.75; visible: !!(parent.ls.maxRateIn || parent.ls.maxRateOut) }
                QQC2.Label {
                    Layout.fillWidth: true
                    visible: !!(parent.ls.maxRateIn || parent.ls.maxRateOut)
                    text: "↓ " + (parent.ls.maxRateIn || "—") + "   ↑ " + (parent.ls.maxRateOut || "—")
                }

                QQC2.Label { text: "Tunnel:"; opacity: 0.75; visible: !!parent.ls.vpnType }
                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    visible: !!parent.ls.vpnType
                    text: (parent.ls.vpnType || "") + (parent.ls.cipher ? " · " + parent.ls.cipher : "")
                }

                QQC2.Label { text: "Endpoint:"; opacity: 0.75; visible: !!parent.ls.serverIp }
                QQC2.Label {
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                    visible: !!parent.ls.serverIp
                    text: (parent.ls.serverIp || "") + (parent.ls.port ? ":" + parent.ls.port : "") + (parent.ls.protocol ? " (" + parent.ls.protocol + ")" : "")
                }

                QQC2.Label { text: "DNS:"; opacity: 0.75; visible: !!parent.ls.pushedDns }
                QQC2.Label { Layout.fillWidth: true; wrapMode: Text.Wrap; visible: !!parent.ls.pushedDns; font: Kirigami.Theme.smallFont; text: parent.ls.pushedDns || "" }
            }

            Kirigami.Separator { Layout.fillWidth: true }

            // Devices on network
            RowLayout {
                Layout.fillWidth: true
                QQC2.Label {
                    text: "Devices on network"
                    font.bold: true
                }
                Item { Layout.fillWidth: true }
                QQC2.Label {
                    visible: !!page.payload.hasApiKey
                    opacity: 0.75
                    font: Kirigami.Theme.smallFont
                    text: (page.payload.sessions || []).length + " / " + (page.payload.maxDevices || 5) + " active"
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                visible: !page.payload.hasApiKey
                wrapMode: Text.Wrap
                opacity: 0.7
                font: Kirigami.Theme.smallFont
                text: "Add an optional AirVPN API key from airvpn.org/apisettings below to see all active devices, plan details, and registration date."
            }

            QQC2.Label {
                Layout.fillWidth: true
                visible: !!page.payload.hasApiKey && (page.payload.sessions || []).length === 0
                opacity: 0.7
                font: Kirigami.Theme.smallFont
                text: page.payload.loading ? "Loading active devices…" : "No active device sessions reported."
            }

            Repeater {
                model: page.payload.hasApiKey ? (page.payload.sessions || []) : []
                delegate: ColumnLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: 1

                    RowLayout {
                        Layout.fillWidth: true
                        QQC2.Label {
                            font.bold: true
                            text: modelData.deviceName || "Device"
                            elide: Text.ElideRight
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            opacity: 0.75
                            elide: Text.ElideRight
                            text: modelData.serverName
                                ? (modelData.serverName + (modelData.serverLocation ? " (" + modelData.serverLocation + ")" : ""))
                                : ""
                        }
                    }
                    QQC2.Label {
                        Layout.fillWidth: true
                        opacity: 0.7
                        font: Kirigami.Theme.smallFont
                        wrapMode: Text.Wrap
                        text: {
                            const parts = []
                            if (modelData.transferred) parts.push(modelData.transferred)
                            if (modelData.exitIp) parts.push("Exit " + modelData.exitIp)
                            if (modelData.vpnIp) parts.push("VPN " + modelData.vpnIp)
                            if (modelData.connectedSince) parts.push("Since " + modelData.connectedSince)
                            return parts.join(" · ")
                        }
                    }
                }
            }

            Kirigami.Separator { Layout.fillWidth: true }

            // Credentials
            QQC2.Label {
                text: "Credentials"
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

                QQC2.Label { text: "API key:" }
                Kirigami.PasswordField {
                    id: apiKey
                    Layout.fillWidth: true
                    placeholderText: page.payload.hasApiKey ? "Saved (optional)" : "Optional (airvpn.org/apisettings)"
                }
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                Item { Layout.fillWidth: true }
                QQC2.Button {
                    visible: !!page.payload.hasApiKey
                    text: "Clear API key"
                    icon.name: "edit-clear"
                    onClicked: page.command({ cmd: "clear_api_key" })
                }
                QQC2.Button {
                    text: "Save"
                    icon.name: "document-save"
                    onClicked: page.command({
                        cmd: "save_account",
                        username: username.text,
                        password: password.text,
                        apiKey: apiKey.text
                    })
                }
            }
        }
    }
}
