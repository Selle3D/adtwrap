# Working as a team

Several packagers can use the same company folders on a file share. There is no server and no database:
everything is in the folders.

## Set it up

1. Make a folder on the share, such as `\\server\Packaging`, with one folder for each company in it.
2. One packager clicks **Create a new company…** and chooses `\\server\Packaging\Contoso`.
3. Everyone else clicks **Find companies in a folder…** and points at `\\server\Packaging`.

![Settings, with the companies](images/settings-company.png)

Give everyone who packages the right to change the package folders. Give the right to change `.adtwrap`,
which holds the company's settings and templates, only to those who look after them. The others can use the
templates but not change them.

## Working at the same time

- One person edits a version at a time. Others can open it to read, or take it over; the first one is
  told.
- What a colleague changes shows when you come back to the window.
- A template or setting someone else has changed is not written over.

## Templates

A template is the company's standard: dialogs, logo, author, exit codes and steps that every package
should have. Make one in *Settings > Templates* and turn on **Default for new packages**.

A package copies the settings when the template is chosen. A later change reaches it only with **Apply
again** on the *General* step. The logo is the exception: it is read at every build.

## Four eyes

With **Require an approval before publishing** in *Settings > Publishing*, nothing is published until a
reviewer has approved the build.

1. Each reviewer gets a certificate with **My certificate**.
2. Whoever looks after the company's settings adds the reviewers to the list.
3. The reviewer opens the package and approves it on the **Publish** step. adtwrap first makes the build
   again on the reviewer's computer and compares every file.

You cannot approve what you built yourself, and a new build needs a new approval. This only holds if
packagers may not write in `.adtwrap`; the [README](../README.md#working-as-a-team) tells what it stops and
what it does not.

## What is kept where

| Shared, in the company folder | Your own, on your computer |
|---|---|
| Packages, builds and test results | Theme, author name and language |
| Templates, logo and company settings | The toolkit's cache |
| Who built, tested and published | The sandbox folder |
| | Passwords and sign-ins, in Windows Credential Manager |

User names are stored with the packages, and everyone who can read the folder can see them. See the
[privacy policy](../PRIVACY.md).

Update adtwrap for everyone before the company starts using something new: an older version refuses
settings it does not know.

Next: [Troubleshooting](troubleshooting.md)
