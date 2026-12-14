# Owner reset

Get the owner back in when they lost their password and passkeys, and lock out anyone else.

Run in the site's folder with the Cloudflare token (`blog guide setup`); ask the owner first.

```sh
blog admin reset
blog admin reset --yes
```

`blog admin reset [--login <owner>] --yes` ends that owner's sessions, passkeys, password, API
tokens (`--keep-tokens` keeps them) and unused invites, makes every browser that signed in before
count again for the site-wide sign-in limit, and prints a 1-hour code for `<origin>/admin/reset`.
No `--yes`: plan only. Both list the other active owners: disable any you do not know. After:
re-add passkeys, rotate webhook secrets and any other secret the admin shows, review users and
invites. `admin.reset_unmarked`: `blog setup`, `blog deploy`, retry; `admin.reset_foreign`:
`blog setup`, retry; `auth.reset_expired` on the page: run it again.
The reset also turns off that owner's two-step sign-in: set it up again after.

## Lost phone and recovery codes

When someone cannot get past the two-step code (phone gone, recovery codes lost), turn their
two-step off. Same folder and Cloudflare token as above; any user, by login. No `--yes`: it
only says whether two-step is on, and changes nothing.

```sh
blog admin two-step-off --login wanda
blog admin two-step-off --login wanda --yes
```

After that they sign in with their password alone (a passkey still works too) and can set
two-step up again on the Account page. It is logged as `auth.two_step_changed`, `cleared`.
