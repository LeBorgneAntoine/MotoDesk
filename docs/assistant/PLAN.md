# Assistant: canvas design and phased plan

Approved on 28 November 2026, with the defaults it proposes (see « To decide » at the end).

## Where it stands today

- A plain chat. The model has **no access to shop data** and is told so.
- The canvas shows the answer again, as markdown. Tables, indicators and permission cards exist
  only in a made-up demonstration shown when no key is set.
- No tool calling, no export, no notice about what is sent to OpenRouter.

## The idea: the model draws, the app fills

The model never receives a table to retype. It asks the app for data, gets back a **handle**
(`q1`: columns, row count, totals), and describes a page that points at it. The app fills the
blocks from the local database.

- Figures cannot be invented or mistyped.
- Little or no personal data leaves the PC.
- Fewer tokens: faster, and cheaper on your OpenRouter credit.
- A page stores its query, so **Actualiser** re-runs it later without calling the model.

The model writes no HTML, JavaScript or SQL. It picks blocks from our native library, so nothing
it writes can run on the PC. (Gemini's canvas runs generated code; ours deliberately does not.)

## Screen

```text
┌ history ┐┌ chat (~400 px) ────────┐┌ canvas (the rest) ──────────────────────────┐
│ + New   ││ You: clients over 300 € ││ Clients à plus de 300 €   ⟳  CSV  PDF  ⤢   │
│ search  ││ last month?             ││ Octobre 2026 · encaissements · > 300 €      │
│ …       ││ ▸ Reading payments  ✓   ││ [ 14 clients ] [ 9 820 € ] [ 701 € moyen ]  │
│         ││ ▸ Building the page ✓   ││ Client        Paiements   Total      ›      │
│         ││ 14 clients, 9 820 €.    ││ Dupont Jean       3       1 240,00 €        │
│         ││ [composer]  [Stop]      ││ …                                           │
└─────────┘└─────────────────────────┘└─────────────────────────────────────────────┘
```

Resizable divider, collapsible history, full-width canvas. Each conversation keeps its pages;
"add the phone numbers" or "make it a chart" edits the current page.

The line under the title (period, filters) is written by the app from the query it ran, not by
the model, so you can check what the figures really are.

## Block library

Every block lives in `motodesk_ui` and in the gallery.

| Family | Blocks |
| --- | --- |
| Text | heading, rich text (markdown), callout, list, divider |
| Figures | indicator row, bar / line / donut chart |
| Data | table (sort, search, totals, click opens the record), key–value list, timeline |
| Records | client, vehicle, sale, product and workshop-order cards |
| Media and links | images already in the app (logo, shared folder), links to screens and records, web links showing their domain |
| Layout | columns, section |
| Interaction | question with choices, action to confirm, document preview (invoice, quote) |

## Tools

**Read.** One `query` tool over a catalogue of datasets written in Rust: clients, vehicles,
payments, sales, sale lines, products, stock movements, workshop orders, suppliers. The model
chooses filters, grouping, sums and sorting; the app builds the SQL with bound parameters.
No free SQL: the existing SQL console is a tool for an administrator, not for a model, and it is
not reused. Plus: search a record, open a record,
and the existing accounting summaries (VAT, sales journal, ageing) and dashboard figures.

"Paid" means money received: payments minus reversals, dated the same way as the accounting
screens. A credit note alone does not reduce it. Walk-in tickets have no client.

**Create.** PDF report (title, text, indicators, long tables over several pages, bar charts),
CSV for Excel, preview and print of existing invoices and quotes, drafted messages to copy.
This reuses the app's own PDF writer; it needs one new layout module and no new library.

**Change.** A write tool never writes. It creates a proposal; the canvas shows exactly what will
change (drawn by the app, before and after); only your click on **Confirmer** runs it, through
the same routes and rules as the normal screens. The model has no way to confirm.

| Level | What | Proposed |
| --- | --- | --- |
| Everyday | clients, vehicles, products, stock movements, workshop orders, draft quotes | with confirmation |
| Fiscal | validate an invoice, take or reverse a payment, credit note | prepared by the assistant, done by you on the usual screen |
| Never | delete, close a period, settings, accounts, backups, network, SQL | not available |

## What leaves the PC

To OpenRouter, and through it to the model's provider: your messages, the conversation so far,
the instructions and tool descriptions, and the results the model is allowed to read.

Proposed default, **protected mode**: names, phones, e-mails, addresses, plates, VIN and free-text
notes are replaced by placeholders (`[client 7]`) in everything the model reads. The screen shows
the real values. Amounts, dates, counts and product names are sent. What you type yourself is
sent as typed.

- A first-use notice, to accept before anything is sent (answers the release audit).
- Under each answer, "Ce qui a été envoyé" shows the exact content, and its cost.
- An administrator can turn the assistant off, or turn protected mode off.
- OpenRouter is asked to use only providers that do not keep or train on data (to be checked
  against its current documentation).
- Never sent: the API key to anyone but OpenRouter, passwords, accounts, fiscal keys.
- No web access in these phases, and no web image is ever loaded by itself.

## How it is built

```text
Composer → local service: agent loop (at most 8 rounds) ⇄ OpenRouter (tool calling)
             ├─ query catalogue  (read-only connection, row cap, masking)
             ├─ canvas tools     (blocks checked against a schema; errors go back to the model)
             └─ proposals        (stored; run only by the confirm route)
         ← events: text, step, page, block, proposal, cost, done / error
```

Tests use the OpenRouter stand-in. Live calls with your key: few, small, demo data only.

## Phases, one pull request each

| # | Delivers | You can then |
| --- | --- | --- |
| 0 | `.secrets/` added to `.gitignore` | not commit the key by accident |
| 1 | Service: tool loop, query catalogue (clients, payments, sales), masking, events | (service only, proven by tests) |
| 2 | New canvas: indicators, table, text, steps, Stop, first-use notice | ask your 300 € question and get the table |
| 3 | Rest of the datasets and blocks: charts, record cards, links, images, refresh, page history | explore the whole shop visually |
| 4 | Outputs: PDF report, CSV, document preview and print | produce and share reports |
| 5 | Actions with confirmation (everyday level) | create and update records by asking |

Later, only if you want them: web search, attaching a photo to a message, saved routines,
AI-generated images.

Two points differ from `ARCHITECTURE.md`, which will be rewritten with phase 2: the query
catalogue is new (not an existing route), and fiscal acts are no longer run by the assistant.

## To decide

1. **What the model reads.** Protected mode by default (proposed), or full data.
2. **Fiscal acts.** Prepared only (proposed), or also executed after a reinforced confirmation.
3. **Order.** As above (proposed), or actions (phase 5) before PDF and charts.
