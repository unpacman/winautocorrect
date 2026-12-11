# Medical pack (`en-US-med`) - data sources and attribution

The `en-US-med` pack (`Dictionaries/Languages/en-US-med.acpack`) contains single English words and
misspelling rules only. No definitions, hierarchies, identifiers or other structure from the sources
below are shipped. Per-word origin: `datasets/en-US-med/ingest/provenance.tsv` in the source tree.

| Part | Source | Licence |
|---|---|---|
| Curated MBBS vocabulary (anatomy, physiology, biochemistry, pathology, pharmacology, microbiology, forensic medicine, community medicine, medicine, surgery, OBG, paediatrics, orthopaedics, ENT, ophthalmology, dermatology, psychiatry, anaesthesia, radiology), British/American variants, medical misspelling rules | Original work by the WinAutoCorrect project | MIT OR Apache-2.0 |
| Disease names (word tokens) | Human Disease Ontology, `doid.obo` release 2026-11-30, https://disease-ontology.org | CC0 1.0 (public domain dedication) |
| Human anatomy (word tokens of classes cross-referenced to FMA) | Uberon multi-species anatomy ontology, `basic.obo` release 2026-11-05, http://uberon.org | CC BY 3.0 - attribution below |
| Cell types (word tokens of primary names) | Cell Ontology, `cl-basic.obo` release 2026-11-13, https://obophenotype.github.io/cell-ontology/ | CC BY 4.0 - attribution below |
| Generic drug names (active ingredients) | Drugs@FDA data files, `Products.txt`, US Food and Drug Administration, https://www.fda.gov/drugs/drug-approvals-and-databases/drugsfda-data-files | US Government work, public domain |

## Attribution (CC BY)

* Contains word tokens derived from **Uberon** (c) the Uberon contributors, licensed under the Creative
  Commons Attribution 3.0 Unported licence, https://creativecommons.org/licenses/by/3.0/.
  Mungall CJ, Torniai C, Gkoutos GV, Lewis SE, Haendel MA. Uberon, an integrative multi-species
  anatomy ontology. Genome Biology 2012, 13:R5. Changes: reduced to lower-case single words, filtered.
* Contains word tokens derived from the **Cell Ontology** (c) the CL contributors, licensed under the
  Creative Commons Attribution 4.0 International licence, https://creativecommons.org/licenses/by/4.0/.
  Diehl AD et al. The Cell Ontology 2016: enhanced content, modularization, and ontology
  interoperability. J Biomed Semantics 2016, 7:44. Changes: reduced to lower-case single words, filtered.

No endorsement by the Disease Ontology, Uberon, Cell Ontology or FDA projects is implied.
No data under share-alike or non-commercial terms is used in this pack.
