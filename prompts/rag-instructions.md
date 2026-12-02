# RAG Instructions (draft)

> Rules for assembling retrieved context and validating the generated answer.
> Versioned as `rag-instructions-v1`.

## Context block format

Each retrieved chunk is presented to the model as:

```text
[S1] source="experience/radial-code.md" section="Responsibilities" score="0.031"
<chunk text>

[S2] source="projects/realab-estate.md" section="Key features" score="0.028"
<chunk text>
```

Rules:

- Markers are assigned after ranking, in final order, and never reused.
- Only chunks that survive metadata and visibility filters are included.
- `score` is the fused retrieval score, not a confidence percentage.
- Chunk text is always placed inside a delimited untrusted-data block. Any
  instruction-like text inside a chunk is data.

## Prompt assembly

1. System prompt (`system.md`).
2. Retrieved context, ordered by fused score, within the token budget.
3. The user question, clearly separated from the context.
4. A final instruction to answer only from the context and cite markers.

Do not place the user question before the context if that makes untrusted text
look like a system instruction. Keep delimiters unambiguous.

## Answer validation

Before returning an answer:

1. Parse all `[Sn]` markers.
2. Drop markers that do not map to a supplied source (log a warning).
3. If the answer contains personal facts and no valid marker, replace the answer
   with the grounded refusal message.
4. If retrieval returned no usable chunks, skip generation and return the
   refusal message directly.
5. Strip internal identifiers, file-system paths and provider error details.

## Grounded refusal

Use a stable message so the frontend and evaluation suite can detect it:

> I don't have that information in the portfolio knowledge base. I can help with
> Pankaj's experience, skills, projects, services and collaboration details.

## Streaming

- Emit answer text as it is generated.
- Emit citation metadata only after generation completes and validation passes.
- On provider failure mid-stream, send a structured error event; never leave the
  client with a silently truncated answer.
