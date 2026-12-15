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

    LiteralMessage {
        id: activeMountBanner
        objectName: "activeMountBanner"
        Layout.fillWidth: true
        position: Kirigami.InlineMessage.Position.Header
        type: mountBannerRoot.appBackend.mount_just_succeeded
            ? Kirigami.MessageType.Positive
            : Kirigami.MessageType.Information
        visible: mountBannerRoot.appBackend.active_mount_count > 0
        icon.name: "folder-open-symbolic"
        plainText: i18n(
            "Mounted read-only: %1 (%2)",
            mountBannerRoot.appBackend.active_mount_destination_name,
            mountBannerRoot.appBackend.active_mount_point
        )
        actions: [
            Kirigami.Action {
                objectName: "activeMountOpenFolderAction"
                icon.name: "document-open-folder-symbolic"
                text: Texts.label("open_folder")
                enabled: mountBannerRoot.appBackend.active_mount_open_path !== ""
                onTriggered: Qt.openUrlExternally("file://"
                    + mountBannerRoot.appBackend.active_mount_open_path
                        .split("/").map(encodeURIComponent).join("/"))
            },
            Kirigami.Action {
                objectName: "activeMountShowCommandAction"
                icon.name: "utilities-terminal-symbolic"
                text: Texts.label("show_command")
                enabled: mountBannerRoot.appBackend.active_mount_destination_id !== ""
                onTriggered: mountBannerRoot.rootWindow.openShowCommandDialog(
                    mountBannerRoot.appBackend.getCommandText(
                        "mount",
                        "",
                        mountBannerRoot.appBackend.active_mount_destination_id
                    ),
                    mountBannerRoot.appBackend.active_mount_destination_name
                )
            },
            Kirigami.Action {
                objectName: "activeMountUnmountAction"
                icon.name: "media-eject-symbolic"
                text: i18n("Unmount")
                enabled: !mountBannerRoot.appBackend.mount_busy
                    && mountBannerRoot.appBackend.active_mount_destination_id !== ""
                onTriggered: mountBannerRoot.appBackend.unmountDestination(
                    mountBannerRoot.appBackend.active_mount_destination_id
                )
            }
        ]
    }
}
