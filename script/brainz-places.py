#!/usr/bin/env python3
"""Build assets/brainz/places.tsv, the offline place list behind Quick Tools' time zones.

Usage: script/brainz-places.py DIR
DIR holds cities15000.txt, admin1CodesASCII.txt and countryInfo.txt from
https://download.geonames.org/export/dump/ (GeoNames, CC BY 4.0).

Rows, tab separated:
  Z  zone identifiers, referenced below by position
  C  country code, main zone, all zones, name       (main zone = the capital's)
  A  country.region, main zone, all zones, name, postal code
  P  city, country or country.region, zone          (largest population first)
"""
import collections
import pathlib
import sys

source = pathlib.Path(sys.argv[1])
target = pathlib.Path(__file__).resolve().parent.parent / "assets/brainz/places.tsv"
# Countries whose regions people name in a query.
REGIONS = {"US", "CA", "AU"}
CANADA = {"01": "AB", "02": "BC", "03": "MB", "04": "NB", "05": "NL", "07": "NS", "08": "ON",
          "09": "PE", "10": "QC", "11": "SK", "12": "YT", "13": "NT", "14": "NU"}
AUSTRALIA = {"01": "ACT", "02": "NSW", "03": "NT", "04": "QLD", "05": "SA", "06": "TAS", "07": "VIC", "08": "WA"}

cities = []
for line in (source / "cities15000.txt").read_text().splitlines():
    f = line.split("\t")
    cities.append(dict(name=f[1], kind=f[7], country=f[8], region=f[10], people=int(f[14]), zone=f[17]))
cities.sort(key=lambda c: (-c["people"], c["name"], c["country"], c["region"]))

fallback = collections.defaultdict(list)
for line in pathlib.Path("/usr/share/zoneinfo/zone.tab").read_text().splitlines():
    if line and not line.startswith("#"):
        code, _, zone = line.split("\t")[:3]
        fallback[code].append(zone)

zones = []
def index(zone):
    if zone not in zones:
        zones.append(zone)
    return str(zones.index(zone))

def summarize(rows):
    people = collections.Counter()
    for row in rows:
        people[row["zone"]] += max(1, row["people"])
    return [zone for zone, _ in people.most_common()]

rows = []
for line in (source / "countryInfo.txt").read_text().splitlines():
    if line.startswith("#") or not line.strip():
        continue
    f = line.split("\t")
    code, name = f[0], f[4]
    local = [c for c in cities if c["country"] == code]
    used = summarize(local) + [z for z in fallback[code] if z not in summarize(local)]
    if not used:
        continue  # Uninhabited, without a zone of its own.
    main = next((c["zone"] for c in local if c["kind"] == "PPLC"), used[0])
    rows.append(["C", code, index(main), ",".join(index(z) for z in used), name])

for line in (source / "admin1CodesASCII.txt").read_text().splitlines():
    key, name = line.split("\t")[:2]
    country, code = key.split(".")
    used = summarize(c for c in cities if c["country"] == country and c["region"] == code)
    if country not in REGIONS or not used:
        continue
    postal = {"CA": CANADA, "AU": AUSTRALIA}.get(country, {}).get(code, code)
    rows.append(["A", key, index(used[0]), ",".join(index(z) for z in used), name, postal])

seen = set()
for c in cities:
    where = f'{c["country"]}.{c["region"]}' if c["country"] in REGIONS else c["country"]
    if (c["name"], where) not in seen:
        seen.add((c["name"], where))
        rows.append(["P", c["name"], where, index(c["zone"])])

header = ["# Place data from GeoNames (https://www.geonames.org), CC BY 4.0. Built by script/brainz-places.py."]
target.write_text("\n".join(header + ["Z\t" + "\t".join(zones)] + ["\t".join(r) for r in rows]) + "\n")
print(target, target.stat().st_size, collections.Counter(r[0] for r in rows), len(zones))
