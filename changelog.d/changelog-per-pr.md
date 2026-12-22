### Gewijzigd
- Elke pull request zet zijn changelogregels in een eigen bestand in `changelog.d/`, zodat
  pull requests elkaar niet meer blokkeren in `CHANGELOG.md`. `scripts/changelog.py`
  voegt ze bij een release samen; CI controleert de afspraak.
