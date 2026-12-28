declare const __VERSION__: string;

const AT = `FerraroGage/Lumus/blob/v${__VERSION__}/remote/Lumus_GPU.ipynb`;
/** The notebook of this very version, so the two always fit together. */
export const NOTEBOOK = `https://colab.research.google.com/github/${AT}`;
export const KAGGLE = `https://www.kaggle.com/kernels/welcome?src=https://github.com/${AT}`;
export const COMMAND = `curl -fsSL https://raw.githubusercontent.com/FerraroGage/Lumus/v${__VERSION__}/remote/lumus_remote.py | python3 -`;
export const RULES = "https://research.google.com/colaboratory/faq.html";
