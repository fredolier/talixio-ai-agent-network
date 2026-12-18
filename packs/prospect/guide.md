# Looking for prospects: the "prospect" pack

`company-search` reads France's public register of companies, the State's
[API Recherche d'entreprises](https://recherche-entreprises.api.gouv.fr) (open data, no account, no key):
the **active** companies whose name or activity match the words, in a department or a postcode, with a NAF
activity code if given. 25 at most, one request a run. Only company facts come out: name, SIREN, town,
activity code, size band, creation date and the page on annuaire-entreprises.data.gouv.fr. No person's name
(the register lists directors: they are not read), no street address.

The role `prospect/finder` turns a customer profile given by its parent into a few searches and writes a
file of 5 to 20 companies, each with why it fits. It contacts nobody and guesses no address: the person reads
the file and decides who becomes a prospect (in Talixio's assistant: « note … comme prospect »), and the
assistant writes the emails, each approved by the person.

The register allows about 7 requests a second per address; the role keeps to ten searches a profile. The
command needs `recherche-entreprises.api.gouv.fr` reachable from the machine that runs it.
