import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigami.delegates as KD

ColumnLayout {
    id: page

    property var payload: ({})
    signal command(var obj)

    readonly property var rows: {
        const src = payload.apps || []
        const q = search.text.trim().toLowerCase()
        if (!q) return src
        return src.filter(a => a.name.toLowerCase().includes(q) || (a.comment || "").toLowerCase().includes(q))
    }

    spacing: Kirigami.Units.smallSpacing

    Kirigami.Heading {
        level: 3
        text: "Apps Bypassing VPN"
        Layout.fillWidth: true
    }
    QQC2.Label {
        text: "Switched-on apps use your regular internet connection."
        opacity: 0.7
        wrapMode: Text.Wrap
        Layout.fillWidth: true
    }

    Kirigami.InlineMessage {
        Layout.fillWidth: true
        type: Kirigami.MessageType.Warning
        visible: page.payload.helperOk === false
        text: "The split tunneling service isn't running. Start airdeck-helper.service."
    }

    Kirigami.SearchField {
        id: search
        Layout.fillWidth: true
        placeholderText: "Search apps"
    }

    QQC2.ScrollView {
        id: appsScroll
        Layout.fillWidth: true
        Layout.fillHeight: true
        QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff

        ListView {
            id: list
            clip: true
            model: page.rows
            reuseItems: true

            section.property: "section"
            section.delegate: Kirigami.ListSectionHeader {
                required property string section
                width: appsScroll.availableWidth
                text: section
            }

            delegate: KD.SwitchSubtitleDelegate {
                required property var modelData
                width: appsScroll.availableWidth
                text: modelData.name
                subtitle: modelData.comment
                icon.name: modelData.icon.startsWith("/") ? "" : modelData.icon
                icon.source: modelData.icon.startsWith("/") ? "file://" + modelData.icon : ""
                checked: modelData.bypassed
                onToggled: page.command({ cmd: "toggle_app", id: modelData.id, value: checked })
            }

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: list.count === 0
                icon.name: "edit-find"
                text: "No apps found"
            }
        }
    }
}
