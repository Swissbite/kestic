---
title: Own server with own certificate
description: Trust a self-signed or private certificate authority system-wide so Kestic can connect to your HTTPS rest-server.
section: guides
order: 26
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

*Advanced guide — only needed if you run your own HTTPS `rest-server` with a self-signed or private certificate. You can skip this page if you back up to a USB drive, local folder, SFTP server, or commercial cloud storage.*

If you run your own `rest-server` over HTTPS with a self-signed certificate or a private certificate authority (CA), `restic` rejects the connection with `x509: certificate signed by unknown authority` until your operating system trusts that CA.

> Kestic does not have a separate field for per-destination CA certificates or client certificates in the current version. Instead, Kestic uses your system's certificate trust store.

## Before you install: check the SAN extension

Because `restic` uses Go's TLS library, your server certificate must list the server's hostname or IP address in a **Subject Alternative Name (SAN)** extension (`DNS:backup.local` or `IP:192.168.1.10`) — putting the hostname only in the legacy Common Name (`CN`) field is rejected even after trusting the CA.

## Install your CA certificate system-wide

On Debian, Ubuntu, TUXEDO OS, and derivatives:

1. Obtain your CA certificate in PEM format and save it with a `.crt` extension (for example `my-backup-ca.crt`).
2. Copy the certificate into `/usr/local/share/ca-certificates/`:

    ```bash
    sudo cp my-backup-ca.crt /usr/local/share/ca-certificates/
    ```

3. Update the system certificate store:

    ```bash
    sudo update-ca-certificates
    ```

4. Return to Kestic and click **Test Connection** on your destination.

No restart of Kestic or the background service is required after `sudo update-ca-certificates` completes — each `restic` invocation reads the updated system trust store immediately. If the certificate is trusted and carries a matching SAN, **Test Connection** succeeds right away. See also [Troubleshooting: Server certificate not trusted](../troubleshooting/index.md#certificate_untrusted).
