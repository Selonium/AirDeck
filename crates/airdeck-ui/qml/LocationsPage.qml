import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

ColumnLayout {
    id: page

    property var payload: ({})
    signal command(var obj)

    property bool showServers: false

    readonly property var rows: {
        const src = (showServers ? payload.servers : payload.countries) || []
        const q = search.text.trim().toLowerCase()
        if (!q) return src
        return src.filter(r => (r.name || "").toLowerCase().includes(q)
            || (r.code || "").toLowerCase().includes(q)
            || (r.city || "").toLowerCase().includes(q)
            || (r.country || "").toLowerCase().includes(q))
    }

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
            onActivated: (i) => page.command({ cmd: "sort", value: ["ping", "load", "name"][i] })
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
            model: page.rows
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
                required property var modelData
                width: locScroll.availableWidth
                highlighted: !!modelData.selected
                onClicked: page.showServers
                    ? page.command({ cmd: "pick", kind: "server", value: modelData.name })
                    : page.command({ cmd: "pick", kind: "country", value: modelData.code })

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        QQC2.Label {
                            Layout.fillWidth: true
                            text: rowItem.modelData.name
                            elide: Text.ElideRight
                        }
                        QQC2.Label {
                            Layout.fillWidth: true
                            opacity: rowItem.highlighted ? 0.9 : 0.7
                            font: Kirigami.Theme.smallFont
                            elide: Text.ElideRight
                            text: page.showServers
                                ? rowItem.modelData.city + ", " + rowItem.modelData.country
                                : rowItem.modelData.count + (rowItem.modelData.count === 1 ? " server" : " servers") + ", least busy: " + rowItem.modelData.best
                        }
                    }
                    QQC2.Label {
                        text: rowItem.modelData.load + "%"
                        color: rowItem.highlighted ? Kirigami.Theme.highlightedTextColor : page.loadColor(rowItem.modelData.load)
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                    }
                    QQC2.Label {
                        text: rowItem.modelData.ping >= 0 ? rowItem.modelData.ping + " ms" : "–"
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
