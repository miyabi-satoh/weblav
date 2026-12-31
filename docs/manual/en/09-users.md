# Manage users

## Add a user

1. On the “Users” tab in the admin pages, select “Add user...”.

   ![The Users tab and user list](images/users-page.webp)

2. Choose and enter a username and password, then select “Add”.

   ![The Add user screen](images/user-add.webp)

After you add the user, their edit page opens. To make them an administrator, choose “Admin” under “Role”, then select “Save” (→ “Change a username or role” below).

## Roles

- **Standard user**: Can register content. They can change or delete only content they registered. They cannot change content registered by other people. They cannot open the admin pages.
- **Admin**: Can change or delete all content. They can also manage users, shares, and site settings.

Change your own username and password from the menu under your username at the top right. Unless you are the “User running WebLAV” described below, you can also delete your own account there (→ [Log in and display](03-account.md)).

Some rows in the “Users” list do not open.

- **The row marked “(you)”**: This is you. To make yourself a standard user, ask another administrator.
- **The row marked “User running WebLAV”**: This is the person who uses the WebLAV window on the computer running WebLAV.
  This user is always an administrator, so that the window can be used without logging in. Other administrators cannot change this user's name, role, or password, or delete the user. This user cannot become a standard user or delete their own account either.

What standard users can do in a share (view, add, move, delete) is set for each share. To give a person different permissions, in “Shares” in the admin pages, select the share row to open its edit page, then add that person under “Per-user exceptions” and choose their permission in the “Permissions” section (→ [Add shares](04-shares.md)). Administrators can do everything in every share.

## Reset a password

When someone forgets their password, an administrator chooses a new password and tells them.

1. In the “Users” list, select the person's row to open their edit page.
2. Select “Reset password...” next to the username.
3. Enter a new password, then select “Save”.

   ![The Reset password screen](images/user-password.webp)

Resetting the password also makes that user's recovery code stop working. Ask them to create a new one.

Users with a recovery code can also reset their own password (→ [Log in and display](03-account.md)).

## Change a username or role

1. In the “Users” list, select the person's row. Their edit page opens.
2. Change “Username” or “Role”, then select “Save” in that section.

   ![The user edit page](images/user-edit.webp)

After changing a username, let them know to log in with the new username from now on, including when they use their saved recovery code. Users can also change their own username (→ [Log in and display](03-account.md)).

## Delete a user

1. In the “Users” list, select “⋮” on the row, then choose “Delete...”. (You can also use the “Delete” section at the bottom of the edit page.)

   ![The user row menu](images/user-menu.webp)

2. Select “Delete”.

   ![The Delete user confirmation](images/user-delete.webp)

Content registered by the deleted user remains, and only administrators can change it.
Content items with “Creator only” visibility become “Hidden”. To show them again, an administrator chooses a new “Visibility” on the content edit page.
If someone will take over, choose that person under “Creator” on the content edit page, then select “Save”.
The record of what they did is kept.
