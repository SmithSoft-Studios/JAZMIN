"""A stored file's per-group actions and page in a shared file (spec 6.8, USER-GUIDE 19.3).

    python examples/file_enrichment.py          (in python/, with the package installed)

It writes an access-controlled file whose `report.html` has different actions for two file groups and is a page of
the document, opens it as the owner (who reads the groups, the per-group actions and the page) and as an access key
that sees the file through both groups (who reads what either group allows and the page, but not the owner's view).
The keys are made up; never use example keys for real data.
"""

import tempfile
from pathlib import Path

import jazmin

COLUMNS = [{"name": "id", "type": "int"}, {"name": "country", "type": "string"}]
ROWS = [{"id": i, "country": ["ZA", "BW", "NA"][i % 3]} for i in range(30)]


def main():
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "report.jzm"
        owner = jazmin.generate_key()
        viewer = jazmin.generate_access_key(owner)  # sees report.html through ZA (its partition) and the template group

        jazmin.write(
            path, COLUMNS, ROWS, key=owner,
            access={
                "partition_by": "country",
                "grants": [{"key": viewer, "rows": ["ZA"], "columns": ["*"], "files": ["template"]}],
            },
            files=[
                {"path": "index.html", "content": b"<h1>Report</h1>"},
                {
                    "path": "report.html",
                    "content": b"<h1>ZA report</h1>",
                    "groups": ["ZA", "template"],
                    # Downloads and printing differ per group; a key in several groups may do what any of them allows.
                    "group_actions": {"ZA": {"print": False, "pdf": False}, "template": {"print": True}},
                    # The file is a page of the document, shown as a tab after package.pages, by order.
                    "page": {"title": "Report", "order": 2},
                },
            ],
            package={"entry": "index.html", "title": "Report"},
        )

        with jazmin.open(path, key=owner) as reader:
            report = next(f for f in reader.files if f["path"] == "report.html")
            print("owner groups:       ", report["groups"])
            print("owner group_actions:", report["group_actions"])
            print("owner page:         ", report["page"])
            print("owner actions:      ", report["actions"], "(what either group allows)")

        with jazmin.open(path, key=viewer) as reader:
            report = next(f for f in reader.files if f["path"] == "report.html")
            print("viewer actions:     ", report["actions"])
            print("viewer page:        ", report["page"])
            print("viewer group_actions:", report.get("group_actions"), "(only the owner sees each group's actions)")
            print("viewer groups:      ", report.get("groups"), "(an access key is not told the groups)")


if __name__ == "__main__":
    main()
