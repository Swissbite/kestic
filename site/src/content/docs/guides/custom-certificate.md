---
title: Own server with own certificate
description: Trust a self-signed or private certificate authority system-wide so Kestic can connect to your HTTPS rest-server.
section: guides
order: 26
---
<!-- SPDX-FileCopyrightText: 2026 David Däster <david@daester.net> -->
<!-- SPDX-License-Identifier: CC-BY-SA-4.0 -->

If you run your own `rest-server` over HTTPS with a self-signed certificate or a private certificate authority (CA), restic rejects the connection with `x509: certificate signed by unknown authority` until your system trusts that CA.

> Kestic does not have a separate field for per-destination CA certificates or client certificates in the MVP. Instead, Kestic uses your system's certificate trust store.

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

4. Return to Kestic and click **Test connection** on your destination.

If the certificate is trusted by the system, the connection test succeeds without further configuration. See also [Troubleshooting: untrusted server certificate](../troubleshooting/index.md#certificate_untrusted).
