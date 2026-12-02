# Prompts: examples and tips

A prompt says what to make of what you said. Pick one on the record
page; add, edit and delete them in Settings → Prompts.

Ramble comes with six: *Summary*, *Clean text*, *Agent tasks*, *Meeting
notes*, *Message* and *Commit message*. Read them in Settings → Prompts
to see how they're written. *Restore built-in prompts* puts them back
as they came, and keeps any of your own.

## What Ramble already asks for

Every request starts with the same instructions, before your prompt.
They ask the model to:

- write it as you, in the first person, never "the speaker"
- write in the language you spoke, or the one picked on the record page
- fix words the speech model misheard, using your vocabulary
- add nothing you didn't say
- reply with the text only: no title, no preamble, no sign-off

So a prompt only needs to say what it's for. Repeating these costs
nothing but makes each prompt longer to read.

## Vocabulary, not prompts, for your words

Settings → Prompts → *Vocabulary* is one list that goes with every
prompt. Put product names, tools, people and project words there:

```
LiteLLM, Kubernetes, kubectl, Slint, Ollama, GitHub Actions, Parakeet
```

If the same word keeps coming back wrong, add it, even if it's also an
example in one of your prompts.

If you mix languages, say so there too:

```
LiteLLM, Kubernetes, deploy, pull request, cluster. I mix Spanish and English: keep technical terms and code in English.
```

## More prompts to start from

Paste one into a new prompt and change it to fit.

**Notes to myself**: thinking out loud, kept close to how you said it.

```
Keep it in my words and my order; only cut the false starts and repeats. Short paragraphs, no headings, no bullet points unless I list things.
```

**Standup**

```
Write it as my standup update: Yesterday, Today, Blockers. One line each; "none" when I didn't mention it.
```

**Bug report**

```
Write it as a bug report: what I did, what I expected, what happened instead, and anything I said about where it happens (version, system, browser). Keep error messages exactly as I said them, in backticks. Mark guesses with (?).
```

**Reply to an email**: say what you want to answer; it writes the reply.

```
Write it as an email reply from me. Answer only what I mention, in the order I mention it. Friendly and plain, no "I hope this finds you well". Under 150 words.
```

**Decision log**

```
Write it as a decision record: Decision (one sentence), Why (the reasons I gave), Alternatives (what I ruled out and why), Follow-ups. Leave out a section I didn't talk about.
```

## Tips

- **Say what the result looks like,** as you would to a person: the
  sections, bullets or not, how long.
- **Say what to leave out.** "No intro, no sign-off" works better than
  "be concise".
- **Don't let it guess.** For anything you might not say (a date, an
  owner), tell it what to write instead: "(no date)".
- **Keep it short.** Every line is a rule the model tries to follow, and
  short rules are followed better. Small local models especially: with
  Ollama, keep to two or three.
- **Name it for when you'd use it.** The record page shows the names,
  so "Standup" picks faster than "Format 3".
