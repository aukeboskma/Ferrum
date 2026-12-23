#!/usr/bin/env bash
# Procesbeelden, symbolen of faceplates uit een JSON-bestand in een draaiende Skipper laden.
# Loopt via de normale API (/api/hmi/save), dus met jouw gebruiker en in de audit trail.
#
# Wat het doet (veilig om opnieuw te draaien):
#   - Een beeld dat in Skipper nog niet bestaat wordt opgeslagen en meteen vrijgegeven
#     (versie 1.0.0), zodat het in Procesbeelden verschijnt.
#   - Een beeld met dezelfde naam dat al bestaat blijft ongemoeid, ook als het anders is.
#     Wil je het toch vervangen, geef het in het bestand een andere naam of verwijder het
#     eerst zelf.
#   - Klepinstellingen (lijntjes en plek van de tagnaam) worden alleen geladen voor objecten
#     die er nog geen hebben.
#
# Gebruik:
#   deploy/load-displays.sh <beelden.json> [gebruikersnaam] [adres]
#
# Het adres is standaard https://127.0.0.1:8443 (zoals setup-demo-screen.sh het inricht).
# De gebruiker heeft de rol engineer nodig. Het wachtwoord wordt gevraagd.
#
# Bestandsformaat:
#   {"documents": [{"kind": "display", "name": "Mijn beeld", "doc": { ... }}, ...]}
# "doc" is wat de editor opslaat (GET /api/hmi/doc?kind=display&name=...&version=latest
# geeft het terug als {"doc": ...}). "kind" is display, symbol of faceplate.
# Naast "documents" mag er "objects" in staan, de klepinstellingen per object zoals in
# POST /api/hmi/objects: {"objects": {"PV300621": {"open": 426, "closed": 170}}}.

set -euo pipefail

die() { echo "FOUT: $*" >&2; exit 1; }

case "${1:-}" in
    ""|-h|--help) sed -n '2,25p' "$0"; exit 0 ;;
esac
FILE="$1"
[[ -f "$FILE" ]] || die "bestand $FILE bestaat niet"
LOGIN="${2:-${SUDO_USER:-$USER}}"
URL="${3:-https://127.0.0.1:8443}"
URL="${URL%/}"
command -v python3 >/dev/null || die "python3 is nodig"
command -v curl >/dev/null || die "curl is nodig"

read -rsp "Wachtwoord voor $LOGIN: " PW; echo
CURLRC="$(mktemp)"
trap 'rm -f "$CURLRC"' EXIT
chmod 600 "$CURLRC"
# Wachtwoord via een tijdelijk bestand, niet op de opdrachtregel (zichtbaar in ps).
printf 'user = "%s:%s"\n' "$LOGIN" "${PW//\"/\\\"}" > "$CURLRC"
unset PW
# -k: de testinstallatie gebruikt een zelfgemaakt certificaat. Alleen voor 127.0.0.1/localhost.
INSECURE=()
[[ "$URL" =~ ^https://(127\.0\.0\.1|localhost)(:|/|$) ]] && INSECURE=(-k)
api() { curl -fsS --noproxy '*' "${INSECURE[@]}" -K "$CURLRC" "$@"; }

LIST="$(api "$URL/api/hmi/list")" || die "kan $URL/api/hmi/list niet lezen (adres, gebruiker of wachtwoord fout?)"
python3 -c 'import json,sys; sys.exit(0 if json.load(sys.stdin).get("engineer") else 1)' <<<"$LIST" \
    || die "$LOGIN heeft niet de rol engineer"

# Per document: kind<TAB>name<TAB>body voor /api/hmi/save, of SKIP als het al bestaat.
python3 - "$FILE" "$LIST" <<'PY' |
import json, sys
docs = json.load(open(sys.argv[1], encoding="utf-8")).get("documents", [])
have = {(d["kind"], d["name"]) for d in json.loads(sys.argv[2]).get("docs", [])}
for d in docs:
    kind, name = d.get("kind", "display"), d["name"]
    if (kind, name) in have:
        print(f"SKIP\t{kind}\t{name}")
        continue
    body = {"kind": kind, "name": name, "doc": d["doc"], "release": True,
            "comment": "Geladen met load-displays.sh"}
    print(f"SAVE\t{kind}\t{name}\t{json.dumps(body, ensure_ascii=False)}")
PY
while IFS=$'\t' read -r WHAT KIND NAME BODY; do
    if [[ "$WHAT" == SKIP ]]; then
        echo "  $KIND '$NAME' bestaat al: ongemoeid gelaten"
        continue
    fi
    OUT="$(api -H 'content-type: application/json' --data-binary @- "$URL/api/hmi/save" <<<"$BODY")" \
        || die "opslaan van $KIND '$NAME' mislukt"
    VER="$(python3 -c 'import json,sys; print(json.load(sys.stdin).get("version","?"))' <<<"$OUT")"
    echo "  $KIND '$NAME' geladen en vrijgegeven (versie $VER)"
done

# Klepinstellingen: alleen voor objecten zonder eigen instelling.
if python3 -c 'import json,sys; sys.exit(0 if json.load(open(sys.argv[1], encoding="utf-8")).get("objects") else 1)' "$FILE"; then
    HAVE="$(api "$URL/api/hmi/objects")" || die "kan de klepinstellingen niet lezen"
    # Het antwoord kan groot zijn, dus via stdin en niet als argument.
    NEW="$(python3 -c '
import json, sys
new = json.load(open(sys.argv[1], encoding="utf-8"))["objects"]
have = json.load(sys.stdin)["objects"]
print(json.dumps({"objects": {k: v for k, v in new.items() if k not in have}}))' "$FILE" <<<"$HAVE")"
    COUNT="$(python3 -c 'import json,sys; print(len(json.load(sys.stdin)["objects"]))' <<<"$NEW")"
    if [[ "$COUNT" -gt 0 ]]; then
        api -H 'content-type: application/json' --data-binary @- "$URL/api/hmi/objects" <<<"$NEW" >/dev/null \
            || die "klepinstellingen opslaan mislukt"
    fi
    echo "  klepinstellingen: $COUNT geladen, objecten met een eigen instelling ongemoeid gelaten"
fi
echo "Klaar. Open Procesbeelden in Skipper (eventueel de pagina verversen)."
