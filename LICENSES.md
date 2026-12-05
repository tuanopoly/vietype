# Licences

| Asset | Source | Licence | Used in |
| --- | --- | --- | --- |
| English and Vietnamese word frequencies, `data/en-freq.tsv` and `data/vi-freq.tsv` | wordfreq 3.1.1 by Robyn Speer, https://github.com/rspeer/wordfreq, built with `scripts/build-freq.py` | Data CC BY-SA 4.0, code Apache 2.0 | The language detection study in `eval/`, and inside `vietype.exe` since v0.3.0, packed by `scripts/pack-lang-data.py` as `assets/lang-data.txt.gz` until v0.3.7 and as `assets/lang-data.bin.gz` since v0.3.8. The About box credits wordfreq, Robyn Speer and CC BY-SA 4.0. |
| Vietnamese syllable pairs, `data/vi-pairs.tsv` | Titles of the Vietnamese entries of English Wiktionary, https://en.wiktionary.org, taken from the wiktextract file at https://kaikki.org/dictionary/Vietnamese/ and cut into pairs by `scripts/build-pairs.py` | CC BY-SA 4.0 (Wiktionary text is also under the GFDL) | Inside `vietype.exe` since v0.3.5, in the same packed table, and in `eval/`. The About box credits Wiktionary, kaikki.org and CC BY-SA 4.0. |

Test text that is not in the repository and not in `vietype.exe`:

| Asset | Source | Licence | Used in |
| --- | --- | --- | --- |
| ViLexNorm, 10,467 Vietnamese social media comments | Nguyen, Le and Nguyen, EACL 2024, https://github.com/ngxtnhi/ViLexNorm | CC BY-NC-SA 4.0 | Typed through the Composer by `eval/PublicText.cs` and `eval/Tune.cs` from `scratch/public-text/`, which git ignores. No word list or table was built from it. The unit tests hold single words from it, such as `zậy` and `khók`. |
| SMS Spam Collection v.1, 5,574 English text messages | Almeida and Gómez Hidalgo, https://archive.ics.uci.edu/dataset/228/sms+spam+collection | Free to use; the authors ask for a citation | The same two programs, from the same folder. |

Test text that is in the repository and not in `vietype.exe`:

| Asset | Source | Licence | Used in |
| --- | --- | --- | --- |
| Tatoeba sentences, Vietnamese and English | Tatoeba contributors, https://tatoeba.org | CC BY 2.0 FR | Used in `eval/m1/tuning.tsv` and `eval/m1/locked.tsv.gz`. The id after the colon in each row's first field names the sentence, and `https://tatoeba.org/sentences/show/<id>` shows its author. The `vi+en` and `en+vi` rows are changed sentences: one phrase was replaced. |
| Wiktionary word pairs, `eval/m1/glossary.tsv` | Vietnamese entries of English Wiktionary, https://en.wiktionary.org, from the same kaikki.org file as `data/vi-pairs.tsv`, built by `eval/m1_build.py` | CC BY-SA 4.0 (Wiktionary text is also under the GFDL) | Used in `eval/m1/glossary.tsv` to build the mixed rows of `eval/m1/`. |

Everything else in this project was written for it.
