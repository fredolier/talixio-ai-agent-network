# The Business pilot's publications: the "publish" pack

`linkedin-post`, `mastodon-post` and `bluesky-post` publish a post on these networks, `site-publish`
an article on the person's site, `mail-campaign` sends the newsletter to the people who asked for
it, and `site-stats` reads the site's figures. The role `publish/publisher` writes and publishes them.

Publishing is **autonomous** (the person's rule: LinkedIn and the sites need no approval). What
holds it is fixed by the operator, never by an agent:

- **who posts and where**: the LinkedIn token and author, the site's address, account and secret
  are given to these commands alone (page "Secrets"); an agent chooses the text, never the place;
- **a cap a day** per channel (`PUBLISH_MAX_PER_DAY`, 2 by default; one newsletter a day at most), counted in a journal;
- **never the same text twice** (a loop cannot flood the feed);
- **a journal** of every publication (`journal.jsonl` in `PUBLISH_STATE_DIR`, by default
  `~/.talixio-publish` of the user that runs the commands): date, channel, title or size, link;
- **a dry run** (`PUBLISH_DRY_RUN=1`) checks everything and publishes nothing, for a first week.

Put `PUBLISH_STATE_DIR` outside every folder an agent may write, or an agent could empty the
journal and pass the cap. To review before anything goes out, set `approval = true` on the
command (a person answers each run, see "Human approvals"), or `PUBLISH_SITE_STATUS=draft` for the site.

## LinkedIn

1. Make an app on LinkedIn's developer portal with the product "Share on LinkedIn" (a member) or
   "Community Management API" (a company page), and get a token with `w_member_social` or
   `w_organization_social`. A member's token lasts 60 days: the command says when it is refused.
2. On the master, for `publish/linkedin-post`: the secret `PUBLISH_LINKEDIN_TOKEN`, the setting
   `PUBLISH_LINKEDIN_AUTHOR` (`urn:li:person:<id>` or `urn:li:organization:<id>`). `PUBLISH_LINKEDIN_VERSION`
   (YYYYMM, 202611 by default) follows LinkedIn's monthly API versions; each is served a year.

The text is sent as written; LinkedIn's markup (mentions, links in brackets) is escaped, a
hashtag stays a hashtag. With a link, LinkedIn shows a card titled by the file's "# Title".

## The site

- **WordPress**: `PUBLISH_SITE_KIND=wordpress`, `PUBLISH_SITE_URL=https://example.org`, `PUBLISH_SITE_USER` (an author
  account, not an administrator) and its **application password** as the secret `PUBLISH_SITE_SECRET`
  (Users → Profile → Application passwords). Articles go to `/wp-json/wp/v2/posts`.
- **Any other CMS**: `PUBLISH_SITE_KIND=webhook`, `PUBLISH_SITE_URL` = an https endpoint of the site that takes
  `{title, markdown, html, status}`. Each request is signed: `X-Talixio-Timestamp` and
  `X-Talixio-Signature: sha256=HMAC(PUBLISH_SITE_SECRET, timestamp + "." + body)`; the endpoint checks
  the signature and refuses a timestamp older than five minutes.

The Markdown is turned into plain HTML: headings, paragraphs, lists, bold, italic, code and
https links. Raw HTML, images and other links are written as text.

## The site's figures

`site-stats` (no argument) reads this month's visits: visitors (each counted once a day), page views, the last
seven days, the most read pages and where visitors came from. The site's machine counts them from its own access
log, without cookie and without keeping any address, and serves them at `GET <site>/_stats` behind a read-only token.
On the master, for `publish/site-stats`: the secret `PUBLISH_SITE_STATS_TOKEN` (that read-only token, never the
publishing secret) and the setting `PUBLISH_SITE_STATS_URL` (`https://example.org/_stats`). Read the figures before
writing the week's posts, and say in the report which pages were read.

## Mastodon

On the account's server: Preferences → Development → New application, scope `write:statuses`, and
copy its access token. On the master, for `publish/mastodon-post`: the secret `PUBLISH_MASTODON_TOKEN`
and the setting `PUBLISH_MASTODON_URL` (`https://mastodon.social`, the server's address and nothing
after it). `PUBLISH_MASTODON_MAX` is the server's limit (500 by default; some servers take more).

## Bluesky

In Bluesky's settings: Privacy and security → App passwords → Add (never the account's own
password). On the master, for `publish/bluesky-post`: the secret `PUBLISH_BLUESKY_PASSWORD` (that app
password), the setting `PUBLISH_BLUESKY_HANDLE` (`name.bsky.social` or the person's own domain), and,
for an account hosted elsewhere, `PUBLISH_BLUESKY_SERVICE` (`https://bsky.social` by default).
`PUBLISH_LANGUAGE` (`fr` by default) tells Bluesky the posts' language. Links and hashtags are made
clickable; a post is 300 characters at most.

## The newsletter

`mail-campaign <file>` sends a plain-text mail, the file's "# Subject" first line as its subject, to
each person on a list the operator keeps, one mail per person (nobody sees another address), at
most one campaign a day. Each mail ends with an unsubscribe line and carries a `List-Unsubscribe`
header: a reader unsubscribes by answering "unsubscribe" to `PUBLISH_MAIL_FROM`.

- `PUBLISH_MAIL_LIST`: a text file, one address per line (`address,name` is accepted, `#` starts a
  comment), **only people who asked for these mails** (in Europe, a newsletter to a person needs their
  consent; keep where and when each one asked).
- `PUBLISH_MAIL_SUPPRESS`: the addresses that asked to stop, one per line; they are left out even if
  they are still on the list. Add a reader there the day they ask (the assistant or the person reads
  the replies; this command does not read mail).
- Both files belong to the user that runs the commands (or root), are not writable by anyone else
  (`chmod 600`, checked), and are outside every folder an agent may write: an agent never chooses who
  receives the mail.
- The account: `PUBLISH_MAIL_HOST`, `PUBLISH_MAIL_PORT` (465, or 587 with STARTTLS), `PUBLISH_MAIL_USER`,
  `PUBLISH_MAIL_FROM` and the secret `PUBLISH_MAIL_PASSWORD`. Without encryption the password is never
  sent; only a relay on the machine itself (`127.0.0.1`) may take mail in clear, without a password.
- `PUBLISH_MAIL_MAX` (200 by default): a list larger than this sends nothing. Mails leave one a second.

Larger lists, open and click figures, and a one-click unsubscribe link are a mailing service's job
(Brevo, Mailjet…): this command is for a small list of people who know the sender.
