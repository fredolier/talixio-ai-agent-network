# The Business pilot's publications: the "publish" pack

Two commands: `linkedin-post` publishes a post on LinkedIn, `site-publish` an article on the
person's site. The role `publish/publisher` writes and publishes them.

Publishing is **autonomous** (the person's rule: LinkedIn and the sites need no approval). What
holds it is fixed by the operator, never by an agent:

- **who posts and where**: the LinkedIn token and author, the site's address, account and secret
  are given to these commands alone (page "Secrets"); an agent chooses the text, never the place;
- **a cap a day** per channel (`PUBLISH_MAX_PER_DAY`, 2 by default), counted in a journal;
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
