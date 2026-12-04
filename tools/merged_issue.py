"""Move an existing AX card to Done only if the triggering closure came from a merged PR."""
import json
import subprocess
import sys

# These identifiers belong to the Nethercore AX board, not to issue statuses.
PROJECT = "PVT_kwDODrXlRM4BuVOg"
STATUS = "PVTSSF_lADODrXlRM4BuVOgzhsaP5M"
DONE = "98236657"
QUERY = """query($id: ID!, $at: DateTime!, $endCursor: String) {
  node(id: $id) { ... on Issue {
    stateReason closedAt
    timelineItems(last: 1, since: $at, itemTypes: [CLOSED_EVENT]) {
      nodes { ... on ClosedEvent { closer { ... on PullRequest { merged } } } }
    }
    projectItems(first: 100, after: $endCursor) {
      pageInfo { hasNextPage endCursor }
      nodes { id project { id } }
    }
  } }
}"""


def done_card(issue, closed_at):
    if issue["stateReason"] != "COMPLETED" or issue["closedAt"] != closed_at:
        return None  # Reopened, closed for another reason, or this delivery is stale.
    events = issue["timelineItems"]["nodes"]
    if not events:
        raise ValueError("Closure not visible in issue timeline; retry this run")
    if (events[0]["closer"] or {}).get("merged") is True:
        return next((i["id"] for i in issue["projectItems"]["nodes"] if i["project"]["id"] == PROJECT), None)


if __name__ == "__main__":
    issue_id, closed_at = sys.argv[1:]
    pages = subprocess.check_output(["gh", "api", "graphql", "--paginate", "--slurp",
                                     "-f", "query=" + QUERY, "-f", "id=" + issue_id, "-f", "at=" + closed_at])
    for page in json.loads(pages):
        card = done_card(page["data"]["node"], closed_at)
        if card:
            subprocess.run(["gh", "project", "item-edit", "--project-id", PROJECT, "--id", card,
                            "--field-id", STATUS, "--single-select-option-id", DONE], check=True)
            break
