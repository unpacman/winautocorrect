# Antigravity agent prompts - sequence and rules

These prompts are for **Claude Sonnet 4.6 in Antigravity** on YOUR machine. Division of labour:

| Who | Does |
|---|---|
| Antigravity agent | investigates, downloads, runs the provided scripts to PRODUCE files, collects raw evidence, returns deliverables |
| Project engineer (Claude, cloud) | ALL testing, validation, code review, licence checks, integration and judgement |
| You | run the prompts in order, send the deliverables back, and do the final live test |

**Rules for every prompt:** agents do **not** run the test suite and do **not** declare things "passing"; they do not change Rust source
unless a prompt says so; they never weaken or delete anything; they report uncertainty explicitly; deliverables go in a single folder
named exactly as the prompt says, zipped, plus the report text pasted in the chat.

## Sequence
| Step | Prompt file | Needs internet | You send back | Then I do |
|---|---|---|---|---|
| 1 | `P1_data_reconnaissance.md` | yes | `p1_output.zip` + report | audit sources/licences, choose the Aksharantar allow-list, adapt the ingestion script to the real schemas, give you the final P2 command |
| 2 | `P2_data_ingestion.md` | no (uses P1 files) | `p2_output.zip` + report | integrate the data, rebuild packs, run the full release gate, measure accuracy |
| 3 | `P3_windows_build_and_evidence.md` | no | `evidence.zip` + any console errors | analyse the Windows build and CLI/MCP behaviour; fix compile/runtime problems; prepare the final live-test build |
| 4 | (from me) live test | - | results of `docs/LIVE_TEST_GUIDE.md` | fix bugs, final release |

If you are interrupted by a usage limit, send just: `continue`. The current state is always in `docs/PROJECT_STATUS.md`.
