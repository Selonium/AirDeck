import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigami.delegates as KD

ColumnLayout {
    id: page

    property var payload: ({})
    signal command(var obj)

    ListModel { id: appsModel }

    function syncModel(resetScroll) {
        const src = payload.apps || []
        const q = search.text.trim().toLowerCase()
        const next = []
        for (let i = 0; i < src.length; ++i) {
            const a = src[i]
            const name = a.name || ""
            const comment = a.comment || ""
            if (q && !name.toLowerCase().includes(q) && !comment.toLowerCase().includes(q)) {
                continue
            }
            next.push({
                appId: a.id || "",
                name: name,
                comment: comment,
                iconName: a.icon || "application-x-executable",
                bypassed: !!a.bypassed,
                section: a.section || ""
            })
        }

        const savedY = list.contentY
        let sameOrder = appsModel.count === next.length
        if (sameOrder) {
            for (let i = 0; i < next.length; ++i) {
                const cur = appsModel.get(i)
                if (cur.appId !== next[i].appId || cur.section !== next[i].section) {
                    sameOrder = false
                    break
                }
            }
        }

        if (sameOrder) {
            for (let i = 0; i < next.length; ++i) {
                const cur = appsModel.get(i)
                const n = next[i]
                if (cur.name !== n.name) appsModel.setProperty(i, "name", n.name)
                if (cur.comment !== n.comment) appsModel.setProperty(i, "comment", n.comment)
                if (cur.iconName !== n.iconName) appsModel.setProperty(i, "iconName", n.iconName)
                if (cur.bypassed !== n.bypassed) appsModel.setProperty(i, "bypassed", n.bypassed)
            }
            if (resetScroll) {
                list.contentY = 0
            }
            return
        }

        appsModel.clear()
        for (let i = 0; i < next.length; ++i) {
            appsModel.append(next[i])
        }

        if (resetScroll) {
            list.contentY = 0
        } else {
            Qt.callLater(() => {
                const maxY = Math.max(0, list.contentHeight - list.height)
                list.contentY = Math.min(savedY, maxY)
            })
        }
    }

    onPayloadChanged: syncModel(false)
    Component.onCompleted: syncModel(true)

    spacing: Kirigami.Units.smallSpacing

    Kirigami.Heading {
        level: 3
        text: page.payload.splitMode === "include" ? "Apps Using VPN" : "Apps Bypassing VPN"
        Layout.fillWidth: true
    }
    QQC2.Label {
        text: page.payload.splitMode === "include"
            ? "Only switched-on apps use the VPN; everything else uses your regular connection."
            : "Switched-on apps use your regular internet connection."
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
        onTextChanged: page.syncModel(true)
    }

    QQC2.ScrollView {
        id: appsScroll
        Layout.fillWidth: true
        Layout.fillHeight: true
        QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff

        ListView {
            id: list
            clip: true
            model: appsModel
            reuseItems: true

            section.property: "section"
            section.delegate: Kirigami.ListSectionHeader {
                required property string section
                width: appsScroll.availableWidth
                text: section
            }

            delegate: KD.SwitchSubtitleDelegate {
                required property string appId
                required property string name
                required property string comment
                required property string iconName
                required property bool bypassed
                width: appsScroll.availableWidth
                text: name
                subtitle: comment
                icon.name: iconName.startsWith("/") ? "" : iconName
                icon.source: iconName.startsWith("/") ? "file://" + iconName : ""
                checked: bypassed
                onToggled: page.command({ cmd: "toggle_app", id: appId, value: checked })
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
