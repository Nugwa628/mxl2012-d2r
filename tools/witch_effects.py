#!/usr/bin/env python
"""Route the Witch's HD flipbooks through private copies of the classic overlay and state rows."""
import argparse
import json
import os
from pathlib import Path

from txt_migrate import read_tsv, write_tsv

CLOUD_MONSTERS = ("vengeances", "l4dwitch", "l4dwitch2")
CLOUD = "mxl_witch_slayercloud"
WINDUP = "witchpouncewindup"
STATE = "mxl_witch_meslayer"
STATE_ID = "312"


class Table:
    def __init__(self, path):
        self.path = path
        self.header, self.rows = read_tsv(path)

    def named(self, name):
        matches = [row for row in self.rows if row[0] == name]
        if len(matches) != 1:
            raise ValueError(f"{self.path}: expected one {name} row")
        return matches[0]

    def clone(self, source, name, id_col, id_value, **fields):
        id_at = self.header.index(id_col)
        row = self.named(source).copy()
        row[0], row[id_at] = name, id_value
        for column, value in fields.items():
            row[self.header.index(column)] = value
        matches = [r for r in self.rows if r[0] == name or r[id_at] == id_value]
        if not matches:
            self.rows.append(row)
        elif matches != [row]:
            raise ValueError(f"{self.path}: conflicting name or ID for {name} ({id_value})")

    def save(self):
        write_tsv(self.path, self.header, self.rows)


def rows(data):
    excel = data / "global/excel"
    banks = [excel, excel / "base"] if (excel / "base").is_dir() else [excel]
    overlays = [Table(bank / "overlay.txt") for bank in banks]
    clone_names = (CLOUD, WINDUP)
    # Both banks must resolve the same IDs. Reuse allocated IDs on repeat builds.
    next_id = max(int(row[table.header.index("*ID")]) for table in overlays for row in table.rows
                  if row[0] not in clone_names and row[table.header.index("*ID")].isdigit()) + 1
    changed = []
    for bank, overlay in zip(banks, overlays):
        overlay.clone("slayercloud", CLOUD, "*ID", str(next_id))
        overlay.clone("flyingredparticles", WINDUP, "*ID", str(next_id + 1))
        states = Table(bank / "states.txt")
        states.clone("meslayer", STATE, "*ID", STATE_ID, overlay1=CLOUD)

        props = Table(bank / "monprop.txt")
        for name in CLOUD_MONSTERS:
            prop = props.named(name)
            for suffix in ("", " (N)", " (H)"):
                columns = [props.header.index(f"par{i}{suffix}") for i in range(1, 7)
                           if prop[props.header.index(f"prop{i}{suffix}")] == "state"
                           and prop[props.header.index(f"par{i}{suffix}")] in ("232", STATE_ID)]
                if len(columns) != 1:
                    raise ValueError(f"{props.path}: expected one meslayer property for {name}{suffix}")
                prop[columns[0]] = STATE_ID

        skills = Table(bank / "skills.txt")
        pounce = skills.named("Witch Deadly Pounce")
        cast = skills.header.index("castoverlay")
        if pounce[skills.header.index("*Id")] != "73" or pounce[cast] not in ("flyingredparticles", WINDUP):
            raise ValueError(f"{skills.path}: unexpected Deadly Pounce ID or cast overlay")
        pounce[cast] = WINDUP
        changed.extend((overlay, states, props, skills))
    for table in changed:
        table.save()
    print(f"Witch cloud state {STATE_ID}, overlay IDs {next_id}/{next_id + 1} in {len(banks)} Excel bank(s)")


def build(data):
    missiles = data / "hd/missiles/missiles.json"
    lookup = json.loads(missiles.read_text(encoding="utf-8"))
    nova = "mxl_fx_witchpouncenova"
    if lookup.get("witchpouncecenter") != "null" or "witchpouncenova" not in lookup:
        raise ValueError(f"{missiles}: expected Witch pounce rows and an invisible center missile")
    if not (missiles.parent / f"{nova}.json").is_file():
        raise ValueError(f"{missiles}: missing shipped Witch nova definition")
    lookup["witchpouncenova"] = nova
    missiles.write_text(json.dumps(lookup, separators=(",", ":")), encoding="utf-8")
    print(f"witchpouncenova -> {nova}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("step", choices=("rows", "build"))
    parser.add_argument("data", type=Path)
    args = parser.parse_args()
    if os.environ.get("MXL2012_M3D", "1") != "0":
        {"rows": rows, "build": build}[args.step](args.data)


if __name__ == "__main__":
    main()
