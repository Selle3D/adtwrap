# Publishing

Publishing uses the last build, so build and test first. The **Publish** step begins with a list of what
is done and what is left. It reminds you but stops nothing.

![The Publish step with its checklist and the values for Intune](images/publish.png)

Choose the tools you use in *Settings > Publishing*. Those that are off are hidden.

## Intune, by hand

This needs no setup.

1. Click **Make upload files** on the *Intune* tab. adtwrap checks the build and makes the `.intunewin`
   file and the detection script in a folder of your own.
2. In the Intune admin center, add a *Windows app (Win32)* and upload them.
3. Copy the values from *Preview* to the right; each has a **Copy** button.
4. Assign the application to a group.

## Intune, directly from adtwrap

Someone who may administer Microsoft Entra ID sets this up once for the company:

1. Register an application in Entra ID, with the platform *Mobile and desktop applications* and the
   redirect address `http://localhost`.
2. Give it the delegated Microsoft Graph permission `DeviceManagementApps.ReadWrite.All`, with admin
   consent.
3. Write the tenant id and client id in *Settings > Publishing*.

Then click **Publish to Intune**. You sign in as yourself in the browser, and your role in Intune decides
what you may do. If an earlier version was published from adtwrap, the new one replaces it.

adtwrap never assigns an application to anyone. You do that in the admin center.

## Configuration Manager

This needs the Configuration Manager console on the same computer, and the site settings in
*Settings > Publishing*.

1. Click **Dry run (WhatIf)** to see what would happen.
2. Click **Publish**. The files are copied to the company's content share, and the application is made and
   distributed.

## Workspace ONE

Click **Make upload files** and upload the zip and the detection script in the console, under
*Resources > Apps > Native Apps > Internal*. `README-DEPLOY.md` has the value for every field. adtwrap
does not connect to Workspace ONE.

## Review and signing

- A colleague can look through the build and approve it under **Review and approval**. A company can
  require that before anything is published; see [Working as a team](team.md#four-eyes).
- adtwrap can sign the scripts it makes with the company's certificate. Set it in
  *Settings > Publishing*.

What is sent, and where, is in the [privacy policy](../PRIVACY.md).

Next: [New versions](new-versions.md)
