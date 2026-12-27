import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: page

    property var payload: ({})
    signal command(var obj)

    property bool showServers: false

    ListModel { id: locModel }

    function syncModel(resetScroll) {
        const src = (showServers ? payload.servers : payload.countries) || []
        const q = search.text.trim().toLowerCase()
        const next = []
        for (let i = 0; i < src.length; ++i) {
            const r = src[i]
            const name = r.name || ""
            const code = r.code || ""
            const city = r.city || ""
            const country = r.country || ""
            if (q && !name.toLowerCase().includes(q)
                && !code.toLowerCase().includes(q)
                && !city.toLowerCase().includes(q)
                && !country.toLowerCase().includes(q)) {
                continue
            }
            next.push({
                locName: name,
                locCode: code,
                locCity: city,
                locCountry: country,
                locCount: r.count !== undefined ? r.count : 0,
                locBest: r.best || "",
                locLoad: r.load !== undefined ? r.load : 0,
                locPing: r.ping !== undefined ? r.ping : -1,
                locSelected: !!r.selected
            })
        }

        const savedY = list.contentY
        let sameOrder = locModel.count === next.length
        if (sameOrder) {
            for (let i = 0; i < next.length; ++i) {
                const cur = locModel.get(i)
                if (cur.locName !== next[i].locName || cur.locCode !== next[i].locCode) {
                    sameOrder = false
                    break
                }
            }
        }

        if (sameOrder) {
            for (let i = 0; i < next.length; ++i) {
                const cur = locModel.get(i)
                const n = next[i]
                if (cur.locCity !== n.locCity) locModel.setProperty(i, "locCity", n.locCity)
                if (cur.locCountry !== n.locCountry) locModel.setProperty(i, "locCountry", n.locCountry)
                if (cur.locCount !== n.locCount) locModel.setProperty(i, "locCount", n.locCount)
                if (cur.locBest !== n.locBest) locModel.setProperty(i, "locBest", n.locBest)
                if (cur.locLoad !== n.locLoad) locModel.setProperty(i, "locLoad", n.locLoad)
                if (cur.locPing !== n.locPing) locModel.setProperty(i, "locPing", n.locPing)
                if (cur.locSelected !== n.locSelected) locModel.setProperty(i, "locSelected", n.locSelected)
            }
            if (resetScroll) {
                list.contentY = 0
            }
            return
        }

        locModel.clear()
        for (let i = 0; i < next.length; ++i) {
            locModel.append(next[i])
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
    onShowServersChanged: syncModel(true)
    Component.onCompleted: syncModel(true)

    function loadColor(load) {
        if (load < 45) return Kirigami.Theme.positiveTextColor
        if (load < 75) return Kirigami.Theme.neutralTextColor
        return Kirigami.Theme.negativeTextColor
    }

    spacing: Kirigami.Units.smallSpacing

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        Kirigami.SearchField {
            id: search
            Layout.fillWidth: true
            placeholderText: "Search country, city or server"
            onTextChanged: page.syncModel(true)
        }
        QQC2.ToolButton {
            icon.name: "view-refresh"
            display: QQC2.AbstractButton.IconOnly
            text: "Refresh server list"
            enabled: !page.payload.loading
            onClicked: page.command({ cmd: "refresh_servers" })
            QQC2.ToolTip.text: text
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
    }

    RowLayout {
        Layout.fillWidth: true
        spacing: Kirigami.Units.smallSpacing

        QQC2.ButtonGroup { id: viewGroup }
        QQC2.ToolButton {
            text: "Countries"
            checkable: true
            checked: !page.showServers
            QQC2.ButtonGroup.group: viewGroup
            onClicked: page.showServers = false
        }
        QQC2.ToolButton {
            text: "Servers"
            checkable: true
            checked: page.showServers
            QQC2.ButtonGroup.group: viewGroup
            onClicked: page.showServers = true
        }
        Item { Layout.fillWidth: true }
        QQC2.Label { text: "Sort by" }
        QQC2.ComboBox {
            model: ["Ping", "Load", "Name"]
            currentIndex: ["ping", "load", "name"].indexOf(page.payload.sortBy || "ping")
            onActivated: (i) => {
                page.command({ cmd: "sort", value: ["ping", "load", "name"][i] })
                list.contentY = 0
            }
        }
    }

    QQC2.ScrollView {
        id: locScroll
        Layout.fillWidth: true
        Layout.fillHeight: true
        QQC2.ScrollBar.horizontal.policy: QQC2.ScrollBar.AlwaysOff

        ListView {
            id: list
            clip: true
            model: locModel
            reuseItems: true

            header: QQC2.ItemDelegate {
                width: locScroll.availableWidth
                visible: !page.showServers && search.text.length === 0
                height: visible ? implicitHeight : 0
                highlighted: !!page.payload.autoSelected
                onClicked: page.command({ cmd: "pick", kind: "fastest" })
                contentItem: ColumnLayout {
                    spacing: 0
                    QQC2.Label { text: "Automatic"; font.bold: true; Layout.fillWidth: true }
                    QQC2.Label {
                        text: page.payload.autoSub || ""
                        opacity: 0.7
                        font: Kirigami.Theme.smallFont
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
            }

            delegate: QQC2.ItemDelegate {
                id: rowItem
                required property string locName
                required property string locCode
                required property string locCity
                required property string locCountry
                required property int locCount
                required property string locBest
                required property int locLoad
                required property int locPing
                required property bool locSelected
                width: locScroll.availableWidth
                highlighted: locSelected
                onClicked: page.showServers
                    ? page.command({ cmd: "pick", kind: "server", value: locName })
                    : page.command({ cmd: "pick", kind: "country", value: locCode })

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        QQC2.Label {
                            Layout.fillWidth: true
                            text: rowItem.locName
                            elide: Text.ElideRight
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            opacity: rowItem.highlighted ? 0.9 : 0.7
                            font: Kirigami.Theme.smallFont
                            elide: Text.ElideRight
                            text: page.showServers
                                ? rowItem.locCity + ", " + rowItem.locCountry
                                : rowItem.locCount + (rowItem.locCount === 1 ? " server" : " servers") + ", least busy: " + rowItem.locBest
                        }
                    }
                    QQC2.Label {
                        text: rowItem.locLoad + "%"
                        color: rowItem.highlighted ? Kirigami.Theme.highlightedTextColor : page.loadColor(rowItem.locLoad)
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                    }
                    QQC2.Label {
                        text: rowItem.locPing >= 0 ? rowItem.locPing + " ms" : "–"
                        opacity: rowItem.highlighted ? 0.95 : 0.7
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 3
                        Layout.rightMargin: Kirigami.Units.smallSpacing
                    }
                }
            }

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: list.count === 0
                icon.name: page.payload.loading ? "view-refresh" : "edit-find"
                text: page.payload.loading ? "Loading servers…" : "No matches"
            }
        }
    }
}
