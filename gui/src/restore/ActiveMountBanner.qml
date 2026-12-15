// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0

ColumnLayout {
    id: mountBannerRoot
    required property var appBackend
    required property var rootWindow
    spacing: Kirigami.Units.smallSpacing
    visible: mountBannerRoot.appBackend.mount_error_text !== ""
        || mountBannerRoot.appBackend.active_mount_count > 0

    LiteralMessage {
        id: mountErrorBanner
        objectName: "mountErrorBanner"
        Layout.fillWidth: true
        position: Kirigami.InlineMessage.Position.Header
        type: Kirigami.MessageType.Error
        visible: mountBannerRoot.appBackend.mount_error_text !== ""
        plainText: mountBannerRoot.appBackend.mount_error_text
        showCloseButton: true
        onVisibleChanged: {
            if (!visible && mountBannerRoot.appBackend.mount_error_text !== "") {
                mountBannerRoot.appBackend.clearMountFeedback();
                visible = Qt.binding(function() {
                    return mountBannerRoot.appBackend.mount_error_text !== "";
                });
            }
        }
    }

    Repeater {
        model: mountBannerRoot.rootWindow.parseJsonOr(
            mountBannerRoot.appBackend.active_mounts_json,
            []
        )
        delegate: LiteralMessage {
            required property var modelData
            required property int index
            objectName: "activeMountBanner"
            Layout.fillWidth: true
            position: Kirigami.InlineMessage.Position.Header
            type: mountBannerRoot.appBackend.mount_just_succeeded
                ? Kirigami.MessageType.Positive
                : Kirigami.MessageType.Information
            visible: true
            icon.name: "folder-open-symbolic"
            plainText: i18n(
                "Mounted read-only: %1 (%2)",
                modelData.destination_name,
                modelData.mount_point
            )
            actions: [
                Kirigami.Action {
                    objectName: "activeMountOpenFolderAction"
                    icon.name: "document-open-folder-symbolic"
                    text: Texts.label("open_folder")
                    enabled: modelData.open_path !== ""
                    onTriggered: Qt.openUrlExternally("file://"
                        + modelData.open_path
                            .split("/").map(encodeURIComponent).join("/"))
                },
                Kirigami.Action {
                    objectName: "activeMountShowCommandAction"
                    icon.name: "utilities-terminal-symbolic"
                    text: Texts.label("show_command")
                    enabled: modelData.destination_id !== ""
                    onTriggered: mountBannerRoot.rootWindow.openShowCommandDialog(
                        mountBannerRoot.appBackend.getCommandText(
                            "mount",
                            "",
                            modelData.destination_id
                        ),
                        modelData.destination_name
                    )
                },
                Kirigami.Action {
                    objectName: "activeMountUnmountAction"
                    icon.name: "media-eject-symbolic"
                    text: i18n("Unmount")
                    enabled: !mountBannerRoot.appBackend.mount_busy
                        && modelData.destination_id !== ""
                    onTriggered: mountBannerRoot.appBackend.unmountDestination(
                        modelData.destination_id
                    )
                }
            ]
        }
    }

    Connections {
        target: mountBannerRoot.appBackend
        function onMount_busy_destination_idChanged() {
            if (mountBannerRoot.appBackend.mount_busy_destination_id !== "") {
                mountBusyDialog.open();
            } else {
                mountBusyDialog.close();
            }
        }
    }

    Kirigami.Dialog {
        id: mountBusyDialog
        objectName: "mountBusyDialog"
        // Forcing unmount can break open file handles in the file manager: Cancel takes focus.
        readonly property bool cancelTakesFocus: true
        parent: Controls.Overlay.overlay
        y: parent ? Math.round((parent.height - height) / 2) : 0
        padding: Kirigami.Units.largeSpacing
        title: i18n("Force Unmount?")
        standardButtons: Kirigami.Dialog.Cancel
        customFooterActions: [
            DialogAction {
                objectName: "mountBusyForceAction"
                icon.name: "media-eject-symbolic"
                text: i18n("Force Unmount")
                onTriggered: {
                    var destId = mountBannerRoot.appBackend.mount_busy_destination_id;
                    mountBusyDialog.close();
                    mountBannerRoot.appBackend.dismissMountBusyPrompt();
                    mountBannerRoot.appBackend.forceUnmountDestination(destId);
                }
            }
        ]
        footer: DialogFooter { dialog: mountBusyDialog }
        onRejected: mountBannerRoot.appBackend.dismissMountBusyPrompt()
        onClosed: mountBannerRoot.appBackend.dismissMountBusyPrompt()

        ColumnLayout {
            implicitWidth: Kirigami.Units.gridUnit * 24
            spacing: Kirigami.Units.mediumSpacing

            Controls.Label {
                Layout.fillWidth: true
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                text: i18n("The mounted folder is still in use (for example by the file manager). Force unmount?")
            }
        }
    }
}
