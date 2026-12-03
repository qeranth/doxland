export function debounce(fn, wait = 200) {
  let timer = null;
  return function debounced(...args) {
    clearTimeout(timer);
    timer = setTimeout(() => fn.apply(this, args), wait);
  };
}

const log = debounce((value) => console.log("search:", value), 300);
for (const v of ["d", "do", "dox", "doxland"]) log(v);
