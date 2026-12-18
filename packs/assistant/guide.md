# The assistant as the team's memory: the "assistant" pack

The person's Talixio assistant keeps a library (documents, notes, transcripts). With this pack,
the team reads one folder of it, by keywords and one file at a time, and writes nothing there.

## Set it up

1. In the assistant, Settings → My agent team: a **token for the team to read the library** (32
   characters or more, for example `openssl rand -hex 24`) and the **folder** to open (for example
   `/Talixio`; empty means the whole library).
2. Install the pack (`talixio-agent pack install assistant`), restart the master.
3. On the master, page "Secrets", for the command `assistant/assistant-library`:
   `ASSISTANT_LIBRARY_TOKEN` (the same token) and the setting `ASSISTANT_URL` (the assistant's
   https address). Give the command to the role `assistant/archivist`, or to any role that needs
   the library.

## What holds it

- The assistant decides what is open: one folder and its subfolders, **Internal content only**
  (a Confidential or Secret space's folder inside it stays closed), never chats, mail or notes
  outside the library.
- Text comes **as stored**: when the assistant masks names (pseudonymisation), the team sees the
  placeholders, never the real names, since its models may be outside Europe.
- Read only, every read counted on the assistant's side (To handle → My agent team shows how many
  and when). Emptying the token in the assistant closes it at once.
