// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

import QtQuick
import net.daester.kestic 1.0

// Fields, checks and connection test of a destination that is being added or edited.
DestinationDraftState {
    id: draft

    required property var appBackend
    property alias destinationId: draft.destination_id
    property alias typeCard: draft.type_card
    property alias setupMode: draft.setup_mode
    property alias forcedConnectMode: draft.forced_connect_mode
    property alias lastAutoName: draft.last_auto_name
    property alias driveLabel: draft.drive_label
    property alias restPassword: draft.rest_password
    property alias s3Path: draft.s3_path
    property alias accessKeyId: draft.access_key_id
    property alias secretAccessKey: draft.secret_access_key
    property alias sftpPath: draft.sftp_path
    property alias repoPassword: draft.repo_password
    property alias repoPasswordConfirm: draft.repo_password_confirm
    property alias asRecoveryPassphrase: draft.as_recovery_passphrase
    property alias connectionVerified: draft.connection_verified
    property alias testFeedback: draft.test_feedback
    property alias testFeedbackOk: draft.test_feedback_ok
    property alias testNote: draft.test_note
    property alias testNoteConfirmed: draft.test_note_confirmed

    // `HostKeyDto` of the last connection test that met an unknown server or a changed key in
    // Kestic's known_hosts (then with `old_fingerprint_sha256`), else null.
    property var hostKey: null
    // Generic form (B2, Azure, Google Cloud, Swift, rclone): the variables as rows
    // `{name, secret, value, secretTouched}`. A row is changed in place, so the field being typed
    // in keeps its focus; `envRevision` counts the changes for bindings.
    property ListModel envModel: ListModel {}
    property int envRevision: 0
    property var storedSecretNames: []
    property bool _syncingStoredNames: false
    property bool _loadingPrefill: false

    Component.onCompleted: draft.recompute(envModel.count)

    onDestinationIdChanged: draft.recompute(envModel.count)
    onKindChanged: draft.recompute(envModel.count)
    onTypeCardChanged: draft.recompute(envModel.count)
    onSetupModeChanged: draft.recompute(envModel.count)
    onNameChanged: draft.recompute(envModel.count)
    onRestPasswordChanged: draft.recompute(envModel.count)
    onAccessKeyIdChanged: draft.recompute(envModel.count)
    onSecretAccessKeyChanged: draft.recompute(envModel.count)
    onRepoPasswordChanged: draft.recompute(envModel.count)
    onRepoPasswordConfirmChanged: draft.recompute(envModel.count)
    onEnv_jsonChanged: draft.recompute(envModel.count)
    onStored_secret_names_jsonChanged: draft.recompute(envModel.count)
    onStoredSecretNamesChanged: {
        if (_syncingStoredNames) return;
        draft.stored_secret_names_json = JSON.stringify(storedSecretNames || []);
        draft.recompute(envModel.count);
    }

    // The last connection test met a server whose host key no `known_hosts` file has.
    signal hostKeyOffered()
    // «Next» ran the connection test and it succeeded, so the wizard can advance.
    signal advanceRequested()
    property bool advanceAfterTest: false

    readonly property bool kindIsLocal: kind === "local"
    readonly property bool kindIsRest: kind === "rest"
    readonly property bool kindIsS3: kind === "s3"
    readonly property bool kindIsSftp: kind === "sftp"
    readonly property bool kindIsGeneric: kind === "generic"
    // The rclone card asks for the remote only; the URL is `rclone:` and the remote.
    readonly property bool asksRcloneRemote: kindIsGeneric && typeCard === "rclone"
    readonly property var genericErrors: kindIsGeneric
        ? JSON.parse(GuiHelpers.genericFieldsErrors(location, draft.env_checks_json))
        : ({ url: "", env: "" })
    readonly property string restUrlError: kindIsRest ? GuiHelpers.restUrlError(location) : ""
    readonly property bool nameValid: name.trim().length > 0
    readonly property bool locationValid: kindIsS3
        ? endpointValid && bucketValid && s3PathValid && regionValid
        : kindIsSftp ? hostValid && portValid && sftpUserValid && sftpPathValid
        : kindIsGeneric
            ? genericErrors.url === "" && genericErrors.env === ""
            : kindIsRest
                ? /^https?:\/\//i.test(location.trim()) && restUrlError === ""
                : location.trim().length > 0
    readonly property var fieldChecks: JSON.parse(GuiHelpers.destinationFieldChecks(JSON.stringify({
        endpoint: endpoint, bucket: bucket, s3Path: s3Path, region: region,
        host: host, port: port, username: username, sftpPath: sftpPath
    })))
    readonly property bool endpointValid: fieldChecks.endpoint
    readonly property bool bucketValid: fieldChecks.bucket
    readonly property bool s3PathValid: fieldChecks.s3Path
    readonly property bool regionValid: fieldChecks.region
    readonly property bool hostValid: fieldChecks.host
    readonly property bool portValid: fieldChecks.port
    readonly property bool sftpUserValid: fieldChecks.username
    readonly property bool sftpPathValid: fieldChecks.sftpPath
    readonly property string sftpPathError: fieldChecks.sftpPathError
    readonly property bool keysValid: kindIsGeneric
        ? destinationId !== "" || envList().every(function(v) { return !v.secret || v.value.length > 0; })
        : !kindIsS3 || destinationId !== ""
            || (accessKeyId.trim().length > 0 && secretAccessKey.trim().length > 0)
    readonly property bool detailsValid: nameValid && locationValid && keysValid
    readonly property bool lastTestFailed: testFeedback !== "" && !testFeedbackOk && draft.test_input !== "" && draft.test_input === testedInput
    readonly property bool connectionAccepted: connectionVerified && (testNote === "" || testNoteConfirmed)
    readonly property string repoPasswordProblem: setupMode === "init" ? GuiHelpers.passwordProblem(repoPassword) : ""
    readonly property bool repoPasswordAccepted: repoPasswordProblem === ""
    readonly property bool passwordsMatch: repoPassword.length > 0 && repoPasswordAccepted && (setupMode === "connect" || repoPassword === repoPasswordConfirm)
    readonly property bool hasAnyInput: draft.has_any_input

    function testInput() {
        return draft.test_input;
    }

    function connectionKey() {
        return draft.connection_key;
    }

    function envList() {
        var rows = [];
        if (envRevision < 0) return rows;
        for (var i = 0; i < envModel.count; i++) {
            var row = envModel.get(i);
            rows.push({ name: row.name, secret: row.secret, value: row.value, secretTouched: row.secretTouched });
        }
        return rows;
    }

    function envChecks() {
        return JSON.parse(draft.env_checks_json);
    }

    function envChanged() {
        draft.env_json = JSON.stringify(envList());
        envRevision++;
        draft.recompute(envModel.count);
        connectionVerified = false;
        if (destinationId === "" && !appBackend.expert_mode && !forcedConnectMode) {
            setupMode = "init";
            repoPassword = "";
            repoPasswordConfirm = "";
        }
    }

    function addEnvVar() {
        envModel.append({ name: "", secret: false, value: "", secretTouched: false });
        envChanged();
    }

    function removeEnvVar(index) {
        envModel.remove(index);
        envChanged();
    }

    function editEnvVar(index, field, fieldValue) {
        envModel.setProperty(index, field, fieldValue);
        if (field === "secret") {
            envModel.setProperty(index, "secretTouched", true);
        } else if (field === "name" && !envModel.get(index).secretTouched) {
            var suggested = GuiHelpers.envVarSecretByDefault(fieldValue);
            if (suggested || envModel.get(index).value === "") {
                envModel.setProperty(index, "secret", suggested);
            }
        }
        envChanged();
    }

    function syncEnvModelFromRust() {
        var rows = JSON.parse(draft.env_json || "[]");
        envModel.clear();
        rows.forEach(function(v) {
            envModel.append({
                name: v.name || "",
                secret: !!v.secret,
                value: v.value || "",
                secretTouched: v.secretTouched !== undefined ? !!v.secretTouched : true
            });
        });
        envRevision++;
    }

    function syncStoredNamesFromRust() {
        _syncingStoredNames = true;
        storedSecretNames = JSON.parse(draft.stored_secret_names_json || "[]");
        _syncingStoredNames = false;
    }

    function clearSecrets() {
        draft.clearSecretsState();
        syncStoredNamesFromRust();
        syncEnvModelFromRust();
    }

    function loadFromRow(data) {
        draft.loadFromRowJson(JSON.stringify(data || {}));
        syncStoredNamesFromRust();
        syncEnvModelFromRust();
    }

    function prefillData() {
        return JSON.parse(draft.prefillJson());
    }

    function loadPrefill(data) {
        _loadingPrefill = true;
        try {
            draft.loadPrefillJson(JSON.stringify(data || {}));
            syncStoredNamesFromRust();
            syncEnvModelFromRust();
            draft.recompute(envModel.count);
        } finally {
            _loadingPrefill = false;
        }
    }

    property int pendingTrust: 0

    property Connections trustAnswer: Connections {
        target: draft.appBackend
        function onDaemonCallDone(request, ok, result) {
            if (request !== draft.pendingTrust) return;
            draft.pendingTrust = 0;
            draft.runConnectionTest();
        }
    }

    function trustHostKey() {
        var id = hostKey ? hostKey.host_key_id : "";
        hostKey = null;
        pendingTrust = appBackend.trustHostKey(id);
        if (pendingTrust === 0) {
            runConnectionTest();
        }
    }

    function replaceHostKey() {
        var id = hostKey ? hostKey.host_key_id : "";
        hostKey = null;
        pendingTrust = appBackend.replaceHostKey(id);
        if (pendingTrust === 0) {
            runConnectionTest();
        }
    }

    readonly property bool hostKeyCurrent: hostKey !== null && draft.test_input === testedInput
    readonly property bool hostKeyReplaces: hostKeyCurrent && hostKey.old_fingerprint_sha256 !== undefined

    function showError(text, keepErrorKind) {
        if (!keepErrorKind && appBackend) {
            appBackend.clearConnectionTestError();
        }
        testFeedbackOk = false;
        testFeedback = text;
    }

    function onDestinationLocationChanged() {
        if (_loadingPrefill) return;
        if (destinationId === "" && !appBackend.expert_mode && !forcedConnectMode) {
            setupMode = "init";
            repoPassword = "";
            repoPasswordConfirm = "";
        }
        draft.updatePrefilledName();
        draft.recompute(envModel.count);
    }

    onLocationChanged: onDestinationLocationChanged()
    onHostChanged: onDestinationLocationChanged()
    onEndpointChanged: onDestinationLocationChanged()
    onBucketChanged: onDestinationLocationChanged()
    onDriveLabelChanged: onDestinationLocationChanged()
    onSftpPathChanged: onDestinationLocationChanged()
    onUsernameChanged: onDestinationLocationChanged()
    onPortChanged: onDestinationLocationChanged()
    onS3PathChanged: onDestinationLocationChanged()
    onRegionChanged: onDestinationLocationChanged()

    function runConnectionTest() {
        runConnectionTestWith(false);
    }

    function runConnectionTestAndAdvance() {
        runConnectionTestWith(true);
    }

    function runConnectionTestWith(andAdvance) {
        advanceAfterTest = !!andAdvance;
        testNote = "";
        testNoteConfirmed = false;
        hostKey = null;
        if (!detailsValid) {
            advanceAfterTest = false;
            if (appBackend) {
                appBackend.clearConnectionTestError();
            }
            showError(Texts.label("fill_required_fields"));
            return;
        }
        if (appBackend) {
            appBackend.clearConnectionTestError();
        }
        connectionVerified = false;
        testFeedbackOk = false;
        testFeedback = "";
        var mode = draft.effectiveTestMode(appBackend.expert_mode);
        testedInput = testInput();
        testAnswer.track(appBackend.testDestination(fieldsJson(), mode, repoPassword, backendSecretsJson()));
    }

    property string testedInput: ""
    readonly property bool testing: testAnswer.waiting && draft.test_input === testedInput

    property DaemonAnswer testAnswer: DaemonAnswer {
        backend: draft.appBackend
        onAnswered: function(ok, result) {
            draft.showTestResult(ok);
        }
    }

    property Connections secretStoreRetried: Connections {
        target: draft.appBackend
        function onConnectionTestRetried(ok) {
            draft.showTestResult(ok);
        }
    }

    function showTestResult(ok) {
        if (testInput() !== testedInput) {
            advanceAfterTest = false;
            return;
        }
        if (ok && appBackend.connection_test_detected_mode !== "" && !appBackend.expert_mode && !forcedConnectMode) {
            setupMode = appBackend.connection_test_detected_mode;
            testedInput = testInput();
        }
        testNote = ok ? appBackend.connection_test_note : "";
        connectionVerified = ok;
        testFeedbackOk = ok;
        testFeedback = appBackend.connection_test_message;
        if (appBackend.connection_test_host_key !== "") {
            hostKey = JSON.parse(appBackend.connection_test_host_key);
            if (hostKey.old_fingerprint_sha256 === undefined) {
                hostKeyOffered();
            }
        }
        if (ok && advanceAfterTest) {
            advanceAfterTest = false;
            if (connectionAccepted && (setupMode !== "connect" || (repoPassword.length > 0 && repoPasswordAccepted))) {
                advanceRequested();
            }
        } else {
            advanceAfterTest = false;
        }
    }
}
