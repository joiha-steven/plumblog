# Install plumblog on Cloudflare

This page takes you from nothing to a working blog on your own Cloudflare account. You do not need to be a programmer. You do need to be willing to type a few commands into a terminal and copy them exactly.

There is a shorter way if you only want a working blog: the Deploy to Cloudflare button in the [README](../README.md#install) needs no terminal. It isn't ready until release 0.1.2, and it leaves comments off, because it doesn't set up Turnstile. This page is the full way, with your own domain, Turnstile and updates.

**Which release are you on?** The latest download is v0.1.1. This page describes `main`, so a few options are marked *(0.1.2)*: `--region`, `--alias`, `blog setup owner` and `blog posts rerender`. v0.1.1 doesn't know them and stops with an unknown option if you type one. Where it matters, the step says what to do instead.

- [1. What you need and what it costs](#1-what-you-need-and-what-it-costs)
- [2. Make a Cloudflare account](#2-make-a-cloudflare-account)
- [3. Make the API token](#3-make-the-api-token)
- [4. Install it](#4-install-it): [yourself](#4a-do-it-yourself) or [with an AI](#4b-let-an-ai-do-it)
- [5. Your address](#5-your-address)
- [6. After the install](#6-after-the-install)
- [7. When something goes wrong](#7-when-something-goes-wrong)

## 1. What you need and what it costs

You need three things:

- A Cloudflare account. The free plan is enough.
- A computer with a terminal (Terminal on a Mac, PowerShell on Windows, any shell on Linux).
- About half an hour, most of it spent on the token in step 3.

A blog on the free plan costs nothing. Cloudflare's free plan allows 100,000 Worker requests a day, and every page view and every image counts as one. If your blog outgrows that, Workers Paid starts at $5 a month. It lifts the daily limits, and plumblog can then raise its own caps to match: pick Paid in Settings in the admin. plumblog reads your plan from Cloudflare, so it will not let you pick Paid while the account is still on Free. You can start on Free and move up later without reinstalling.

A domain name is optional. Without one, your blog lives at a free `workers.dev` address. Section 5 covers both.

## 2. Make a Cloudflare account

1. Go to [dash.cloudflare.com](https://dash.cloudflare.com) and sign up with your email.
2. Confirm your email when Cloudflare asks.
3. You land on the dashboard. You do not need to add a site or a domain to begin.

You will also see an Account ID. It is a long string of letters and digits that names your account. plumblog can find it by itself when your token can see only one account, which is the usual case, so you can skip it. If you have several accounts, put the ID in `.env` (step 4a) so plumblog knows which one to use. If you do not know where to find it, run `blog setup --check-token` later: it prints the accounts your token can see, with their IDs.

## 3. Make the API token

plumblog does its work through Cloudflare's API, and the API token is its key. It makes your database, your image storage and your Worker with it.

You can also run `blog guide token` at any time. It prints these same steps, generated from what the program really does.

Never use the Global API Key. It can change everything in every account you own, and `blog` cannot use it anyway. Make a scoped token as below.

1. Open [dash.cloudflare.com/profile/api-tokens](https://dash.cloudflare.com/profile/api-tokens).
2. Choose **Create Token**, then **Custom token**.
3. Under **Permissions**, add one row for each line in the tables below. Each row has three dropdowns: type, permission, access.

**Always needed (type: Account)**

| Permission | Access | Why plumblog needs it |
|---|---|---|
| D1 | Edit | Creates and fills the database that holds your posts, users and settings. |
| Workers Scripts | Edit | Uploads the blog itself, its secrets and its schedule, and sets up your address. |
| Workers R2 Storage | Edit | Creates the bucket that holds your images and reads and writes the files in it. |
| Turnstile | Edit | Creates the spam check for sign-in and comments. |
| Account API Tokens | Edit | Lets `blog` make the narrow tokens your blog keeps (statistics, one-click updates), so you make a token only once. |

**Optional, but worth adding**

| Type | Permission | Access | Why |
|---|---|---|---|
| Account | Billing | Read | Lets plumblog see which Workers plan you are on. Without it, setup still works and says it could not tell. The site then uses the free limits until you pick the plan in Settings. |
| Zone | Zone | Read | Only for a custom domain: plumblog uses it to find the domain's zone. Without it, `blog setup --domain` stops with a message that no zone holds your domain. Leave this row out if you use `workers.dev`. |

Then set where the token applies:

4. **Account Resources**: Include, then your one account. Do not choose "All accounts".
5. **Zone Resources** (only if you added the Zone row): Include, Specific zone, then just your blog's domain.
6. Create the token and copy it. Cloudflare shows it only once.

Keep it safe:

- Never paste the token into a chat, an email, an issue or a file you commit to git. Anyone who has it can change your Cloudflare account within the limits above.
- You will store it in a file called `.env` in your blog folder. That file stays on your computer.
- This token can make other tokens, so treat it as the key to the account. Your blog never holds it: `blog setup` and `blog deploy` give it narrower ones.
- If it leaks, go back to the API tokens page and roll it. Rolling gives you a new value and kills the old one.

**If you see** `The API token is missing the permission "..."`, the message names the row you forgot. Edit the token on the API tokens page, add the row, and run the command again.

## 4. Install it

There are two ways. Pick one.

### 4a. Do it yourself

1. Open the [latest release](https://github.com/joiha-steven/plumblog/releases/latest) and download the `blog` file for your computer. The names look like `blog-vX.Y.Z-aarch64-apple-darwin.tar.gz`:
   - Mac with an Apple chip (M1 or newer): `aarch64-apple-darwin`
   - Mac with an Intel chip: `x86_64-apple-darwin`
   - Windows: `x86_64-pc-windows-msvc.zip`
   - Linux: `x86_64-unknown-linux-musl` or `aarch64-unknown-linux-musl`
2. Make a new, empty folder and unpack the file into it. Run every `blog` command from that folder. It keeps your site records and your backups. Your posts do not live there.
3. **Mac only:** a file saved from a browser is blocked until you run this once, in that folder:
   ```sh
   xattr -d com.apple.quarantine blog
   ```
   macOS blocks any program Apple has not checked, and plumblog's releases are not sent to Apple.
4. **Windows only:** wherever this page says `./blog`, type `.\blog.exe`.
5. In the same folder, make a file named `.env` with two lines. Use the token from step 3. The second line is optional when your token sees one account:
   ```
   CLOUDFLARE_API_TOKEN=your-token-here
   CLOUDFLARE_ACCOUNT_ID=your-account-id-here
   ```
6. Check the token:
   ```sh
   ./blog setup --check-token
   ```
   It says the token is valid and prints the account it will use. Fix anything it complains about before going on.
7. Set up Cloudflare:
   ```sh
   ./blog setup
   ```
   This makes the database, the image bucket, the Worker, the secrets and the spam check. It also makes a second, background Worker called `<name>-jobs` with a small database of its own, where plugins do their server work. It has no address of its own, and only your blog can call it. `blog deploy` makes it too on a blog set up before it existed. It prints your site address and a one-time **setup code**. Copy the code now. It is shown only once, works once and expires after 24 hours. It is safe to run `blog setup` again: it finds what already exists by name, and if no owner exists yet it prints a fresh code.
   Until the next step, your address answers with an error (503). That is normal.

   *(0.1.2)* The first time, it asks where your database and images should live. On v0.1.1 there is no such question: skip this paragraph and Cloudflare picks a place close to you. Press Enter to let Cloudflare choose (close to you), or pick the part of the world your readers are in. **This cannot be changed later.** To skip the question, name it: `./blog setup --region asia`. The names are `auto`, `asia`, `oceania`, `europe-west`, `europe-east`, `america-east` and `america-west`. Setup then prints where Cloudflare really put both, since a region is a wish rather than a promise. Moving a blog later means setting up a new one in a new folder under a new `--name` and restoring a backup into it.
8. Put the blog itself online:
   ```sh
   ./blog deploy
   ```
   It downloads the release, checks its hash, backs up, uploads, switches over and checks that the site answers. If the check fails, it puts the old version back by itself.
9. Open `<your site address>/admin/setup` in your browser, enter the setup code and make your owner account.

**If you see** `Cloudflare refused to ...`, check step 3 again: the token's Account Resources must include your account.

### 4b. Let an AI do it

An AI helper that can run commands on your computer (Claude Code, for example) can do steps 4a.5 to 4a.8 for you. It needs two things from you, and one thing it must never get.

- It needs the folder: make the empty folder, put `blog` in it (steps 1 to 4 above) and start the AI there.
- It needs the token, but not in the chat. Make the `.env` file yourself, as in step 4a.5, and tell the AI the file is there.
- It should read the guides first: `blog guide setup` explains setup, deploy and rollback, and `blog guide token` explains the token. The AI can read them itself.

A prompt you can paste:

> I want to install plumblog on my own Cloudflare account. The `blog` program is in this folder and my token is already in `.env`. Do not ask me for the token and never print it. Read `blog guide setup` first. Run `blog setup --check-token`, then `blog setup`, then `blog deploy`. If `blog setup --help` lists `--region`, ask me where my readers are first, because the region cannot be changed later, and pass it to `blog setup`. Show me the site address and the one-time setup code when setup prints them, and tell me to open the address plus `/admin/setup`. If a command fails, show me the exact message and stop. Do not work around it.

After it finishes, check three things yourself:

1. The site address opens and shows a blog page.
2. `<address>/admin/setup` accepts the code and lets you make your account. You do this step, not the AI.
3. `.env` still holds your token and nobody pasted it anywhere else. If you think it leaked, roll it (step 3).

## 5. Your address

**A free `workers.dev` address.** This is the default. `blog setup` uses it and prints it. If your Cloudflare account has never picked a workers.dev name, setup stops and says so: open **Workers & Pages** in the Cloudflare dashboard once, choose a name when it asks, then run `blog setup` again.

**A domain already on Cloudflare.** If the domain is in the same Cloudflare account as your token, run:

```sh
./blog setup --domain blog.example.com
./blog deploy
```

Give only the host name, with no `https://`, no path and no port. Your token needs the Zone row from step 3, limited to this domain.

**A domain you bought somewhere else.** Cloudflare has to manage the domain first. Add the domain to your Cloudflare account, then at the place you bought it, change the domain's nameservers to the two Cloudflare shows you. The domain becomes active once the change spreads. That can take anywhere from a few minutes to a day or more, so do this before you run `blog setup --domain`. Then follow the paragraph above.

**A domain bought at Cloudflare.** Cloudflare Registrar puts the domain in your account, so there is nothing to move. Go straight to `--domain`.

**Adding a domain later.** Run the same two commands, `blog setup --domain blog.example.com` and then `blog deploy`, in your blog folder. *(0.1.2)* Add `--alias www.blog.example.com` to answer on a `www` address too. If your blog already has posts, note that the site address changes. `blog setup` refuses to replace the address stored in the database unless you add `--change-origin`, and passkeys made for the old address stop working. Sign in with your password, then add them again.

A new custom domain may need a few minutes to get its certificate. A warning from `blog deploy` about that is not a failure.

## 6. After the install

- **Sign in.** Go to `<your address>/admin`. Add a passkey if you can: it is faster and safer than a password.
- **Invite writers.** Others can join from the People section of the admin, by invite.
- **Back up.** Run `./blog backup` now and then. It saves the database and every image to the `backups/` folder. Every `blog deploy` also takes a safety bookmark first. More in `blog guide backup`.
- **Update.** Run `./blog update`, then `./blog deploy`. `blog update` downloads a signed release and checks it before it replaces `blog`. Add `--check` to only ask whether there is a newer one. If you turn on "Allow updates from the admin" in Settings, give the blog a Cloudflare account of its own: the token you give it reaches every Worker in its account.
- **Anonymity.** There is one switch in Settings (owner only). When it is on, plumblog keeps no sign-in history, strips and renames uploaded pictures, and refuses PDF, Office, video and archive uploads. The daily update check (0.1.2) stops too: the blog looks for a new version only when you press Check now in Settings > Update. Read the README before turning it on, and use a custom domain, because the `workers.dev` address stays reachable until you have one.
- **Connect an AI.** Your blog speaks MCP at `<your address>/mcp`, so an AI can write posts for you with a token from the admin. Steps are in [guides/connect.md](../guides/connect.md).

## 7. When something goes wrong

**The token is refused, or a permission is missing.** The message names the missing row. Open [the API tokens page](https://dash.cloudflare.com/profile/api-tokens), choose Edit, add the row, and check that Account Resources includes your account. Then run the command again. `./blog guide token` lists every row.

**"The API token can see several accounts."** Put `CLOUDFLARE_ACCOUNT_ID=` and your account's ID in `.env`. The message lists the choices.

**"The API token cannot see any Cloudflare account."** Edit the token and, under Account Resources, include your account.

**"This Cloudflare account has no workers.dev subdomain yet."** Open Workers & Pages in the Cloudflare dashboard once and pick a name, then run `blog setup` again. Or use `--domain`.

**"No zone in this Cloudflare account holds ..."** The domain is not in this account yet, or the token's Zone Resources leave it out, or the Zone Read row is missing. Fix whichever applies and run `blog setup --domain` again. Nothing was changed for the domain.

**The domain is not active yet.** If you just moved the nameservers, wait. Cloudflare marks the domain active when it sees them. Try again later.

**"Cloudflare plan: could not be detected."** This is a warning. Add the optional Account, Billing, Read row to the token and run `blog setup` again, or pick your plan in Settings.

**The Mac says the file cannot be opened or is from an unidentified developer.** Run `xattr -d com.apple.quarantine blog` in the folder that holds it (step 4a.3).

**You forgot your password.** From your blog folder:

```sh
./blog admin reset --yes
```

It ends that owner's sessions, passkeys and password, and prints a code for `<your address>/admin/reset`, valid for one hour. Without `--yes` it only shows what it would do. If the site has several owners, add `--login` and the owner's name. Afterward, add your passkeys again.

**A command failed halfway.** `blog setup` and `blog deploy` are safe to run again. Read the message first: some say not to repeat a step until you have looked at the Cloudflare dashboard.
