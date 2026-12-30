"""Draws docs/screenshots/{crack-thump,places}.png from the WAV files of the examples.

cargo run --release --example render -- out
cargo run --release --example one_shot && mv one_shot.wav out/
uv run --with numpy --with matplotlib tools/pictures.py out"""
import sys
import wave
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

SOUND = 343.0
INK, SOFT, LINE = "#1f2328", "#656d76", "#0b62a4"
plt.rcParams.update({"font.size": 10, "axes.edgecolor": "#d0d7de", "text.color": INK, "axes.labelcolor": SOFT,
                     "xtick.color": SOFT, "ytick.color": SOFT, "axes.spines.top": False, "axes.spines.right": False})


def read(path):
    with wave.open(str(path)) as f:
        frames = np.frombuffer(f.readframes(f.getnframes()), "<i2").reshape(-1, 2)
        return frames.mean(1) / 32768, f.getframerate()


def crack_thump(folder, out):
    sound, rate = read(folder / "one_shot.wav")
    fired, last = 0.1, 0.32
    piece = sound[int(fired * rate):int((fired + last) * rate)]
    ms = np.arange(len(piece)) / rate * 1000
    fig, ax = plt.subplots(figsize=(9, 3), dpi=160)
    ax.plot(ms, piece, color=LINE, lw=0.8)
    thump = 60 / SOUND * 1000
    crack = ms[np.argmax(np.abs(piece) > 0.05)]
    for at, words in ((crack, "crack: the bullet's shock wave"), (thump, "thump: the muzzle blast")):
        ax.axvline(at, color=SOFT, lw=0.8, ls=":")
        ax.text(at + 2, 0.98, words, va="top", color=INK, transform=ax.get_xaxis_transform())
    ax.set(xlim=(0, last * 1000), ylim=(-0.6, 0.6), xlabel="ms after the shot", yticks=[])
    ax.spines["left"].set_visible(False)
    ax.set_title("An AKM fired towards you from 60 m down a street", loc="left", fontweight="bold")
    fig.tight_layout()
    fig.savefig(out / "crack-thump.png")


def places(folder, out):
    names = [("1-open-field", "Open field"), ("2-street", "Street"), ("3-parking-garage", "Parking garage"), ("4-bedroom", "Bedroom")]
    fig, axes = plt.subplots(1, 4, figsize=(11, 3), dpi=160, sharey=True)
    for ax, (name, title) in zip(axes, names):
        sound, rate = read(folder / f"{name}.wav")
        ax.specgram(sound[int(4.65 * rate):int(6.6 * rate)], NFFT=1024, Fs=rate, noverlap=896, cmap="magma", vmin=-125, vmax=-45)
        ax.set_facecolor("black")
        ax.set(yscale="log", ylim=(50, 16000), xlabel="s")
        ax.set_title(title, loc="left", fontweight="bold")
    axes[0].set(ylabel="Hz", yticks=[100, 1000, 10000], yticklabels=["100", "1 000", "10 000"])
    fig.tight_layout()
    fig.savefig(out / "places.png")


if __name__ == "__main__":
    out = Path("docs/screenshots")
    out.mkdir(parents=True, exist_ok=True)
    crack_thump(Path(sys.argv[1]), out)
    places(Path(sys.argv[1]), out)
