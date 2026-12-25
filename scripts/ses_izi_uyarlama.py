"""Ses izi modelini Türkçeye ve ev koşullarına uyarlayan dönüşümü bulur; `ses_izi_modeli.py` onu ağın sonuna ekler.

  python -I scripts/ses_izi_uyarlama.py <izler.jsonl> <kisiler.json> <uyarlama.npz>

Özgün model Türkçe konuşan ayrı kişilerin izlerini birbirine benzetir (ortalama 0,3). Dönüşüm izlerin ortalamasını çıkarır ve
aynı kişinin izini kayıttan kayda değiştiren yönleri kısar (WCCN); kadın ve erkek sesleri eşit ağırlıktadır, ikisini ayıran yön
de kısılır, yoksa sayısı az olan kadınlar birbirine benzer çıkar.

`izler.jsonl`: uyarlamasız modelle (`ses_izi_modeli.py` … `-` …) `examples/izler.rs` çıktısı.
`kisiler.json`: {"yol": ["kişi", "f" | "m" | ""]}.
Kullanılan kayıtlar: Common Voice 17 Türkçe (CC0), 656 kişinin 2.800 kaydı. Her kayıt dört koşulda: yakın; yankılı odada uzak;
kısık; vantilatör, sokak, kalabalık ya da televizyon sesi 5–12 dB altta. Yarısı 0,6–3 saniyeye kısaltıldı ve her biri rastgele
bir mikrofonun tınısından geçirildi. Sınırlar (`lib.rs`) başka 100 kişiyle ölçüldü. Modele kimsenin sesi ya da izi girmez,
yalnızca bu ortalama ve matris girer.
"""
import json
import sys

import numpy as np


def women(means, labels):
    """Kadın konuşmacılar; cinsiyetini yazmamış olanlar yazanlara bakılarak ayrılır."""
    f, m = means[labels == "f"], means[labels == "m"]
    spread = np.cov(np.concatenate([f - f.mean(0), m - m.mean(0)]).T) + 1e-3 * np.eye(means.shape[1])
    w = np.linalg.solve(spread, f.mean(0) - m.mean(0))
    near = means @ w > w @ (f.mean(0) + m.mean(0)) / 2
    return np.where(labels == "", near, labels == "f")


def adapt(prints, speaker, labels):
    """(ortalama, matris): iz → matris · (iz − ortalama)."""
    size = prints.shape[1]
    count = np.bincount(speaker)
    means = np.zeros((len(count), size))
    np.add.at(means, speaker, prints)
    means /= count[:, None]
    female = women(means, labels)
    weight = np.where(female, 0.5 / female.sum(), 0.5 / (~female).sum())
    rest = prints - means[speaker]
    within = (rest * (weight / count)[speaker, None]).T @ rest
    gender = means[female].mean(0) - means[~female].mean(0)
    within = 0.9 * within + 0.1 * np.trace(within) / size * np.eye(size) + 10 * np.outer(gender, gender)
    matrix = np.linalg.cholesky(np.linalg.inv(within)).T
    return weight @ means, matrix / np.sqrt((matrix**2).sum() / size)


if __name__ == "__main__":
    rows, people, out = sys.argv[1:]
    people = json.load(open(people, encoding="utf-8"))
    names, prints, speaker = {}, [], []
    for line in open(rows, encoding="utf-8"):
        row = json.loads(line)
        for print_ in row.get("izler", []):
            prints.append(print_)
            speaker.append(names.setdefault(people[row["yol"]][0], len(names)))
    gender = dict(people.values())
    mean, matrix = adapt(np.array(prints), np.array(speaker), np.array([gender[n] for n in names]))
    np.savez(out, mean=mean, matrix=matrix)
    print(f"{len(names)} kişi, {len(prints)} iz")
