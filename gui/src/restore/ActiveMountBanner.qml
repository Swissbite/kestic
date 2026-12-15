// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import net.daester.kestic 1.0
import "../shared"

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
        model: {
            var raw = mountBannerRoot.appBackend.active_mounts_json;
            if (!raw || raw === "") return [];
            try { return JSON.parse(raw); } catch (e) { return []; }
        }
        delegate: LiteralMessage {
            required property var modelData
            required property int index
            objectName: index === 0
                ? "activeMountBanner"
                : ("activeMountBanner_" + modelData.destination_id)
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
                    objectName: index === 0
                        ? "activeMountOpenFolderAction"
                        : ("activeMountOpenFolderAction_" + modelData.destination_id)
                    icon.name: "document-open-folder-symbolic"
                    text: Texts.label("open_folder")
                    enabled: modelData.open_path !== ""
                    onTriggered: Qt.openUrlExternally("file://"
                        + modelData.open_path
                            .split("/").map(encodeURIComponent).join("/"))
                },
                Kirigami.Action {
                    objectName: index === 0
                        ? "activeMountShowCommandAction"
                        : ("activeMountShowCommandAction_" + modelData.destination_id)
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
                    objectName: index === 0
                        ? "activeMountUnmountAction"
                        : ("activeMountUnmountAction_" + modelData.destination_id)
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
}
