# Style and vocabulary: examples

Settings → Output → *Style and vocabulary* goes into every request
Ramble sends to the summary model. Use it for two things:

- **Your words.** List the names you say often. Parakeet hears sounds,
  not meaning, so "LiteLLM" can come out as "Light Telem". With the
  word in the list, the model puts it back.
- **Your format.** Say what the result should look like, as you would
  to a person.

Ramble already asks for the result in your own voice (first person, as
if you wrote it) and in the language you picked, so there's no need to
repeat that here.

Pick one example below, change the terms to yours, and paste it into the
field. Mixing several makes each one weaker. Keep it to a few lines:
every line is a rule the model tries to follow, and short rules are
followed better.

## Tasks for a coding agent

For talking through changes and pasting the result into Claude Code,
Codex or an issue.

```
Terms I use: LiteLLM, Kubernetes, kubectl, Slint, Rust, Ollama, GitHub Actions. Fix anything that sounds like them.

When I give work, write:
- Context: one or two sentences on what this is about and why.
- Tasks: one change per bullet, starting with a verb. Keep any detail I gave about how, or how to know it's done.
- Don't change: anything I said to keep as is.
- Questions: anything I asked rather than asked for.

When I correct myself, keep only the final version. Keep file names, settings, flags, versions and error messages exactly as I said them, in backticks. Don't add tasks I didn't mention; mark unclear ones with (?). Leave out any section that would be empty.
```

## Meeting notes

For talking right after a call, while you still remember it.

```
Write it as meeting notes:
- Decisions: what we agreed.
- Actions: who does what, by when, one per line, owner first.
- Open: what is still undecided.

Use people's names as I said them. Don't guess a date or an owner I didn't say; write "(no owner)" or "(no date)".
```

## A message to send

For an email or a Slack reply you'd rather say than type.

```
Write it as a message from me, ready to send: a short greeting, then the point in the first sentence. Friendly and plain, no "I hope this finds you well". Under 120 words unless I list several things, then use bullets.
```

## Commit message or pull request

For describing a change you just made.

```
Write a commit message: a subject line under 60 characters in the imperative ("Add …", "Fix …"), a blank line, then what changed and why in short lines. Code names in backticks. No "This commit".
```

## Notes to myself

For thinking out loud and keeping the thought.

```
Keep it in my words and my order; only cut the false starts and repeats. Short paragraphs, no headings, no bullet points unless I list things.
```

## Mixed English and Spanish

For speaking Spanish with English technical terms, or the other way
around. Pick the output language with the language picker on the record
page; this keeps the terms from being translated.

```
I mix Spanish and English. Keep technical terms, product names and code in English, whatever language the result is in: deploy, pull request, cluster, LiteLLM, Kubernetes.
```

## Tips

- **The terms list does the most.** If the same word keeps coming back
  wrong, add it, even when it's already in your instructions as an
  example.
- **Say what to leave out.** "No intro, no sign-off" works better than
  "be concise".
- **Clean text** mode (on the record page) keeps everything you said
  and only tidies it; *Summary* shortens it. Most of these examples fit
  *Summary*; *Notes to myself* also works with *Clean text*.
- **Small local models** follow short instructions best. With Ollama,
  keep to the terms list and one or two format rules.
