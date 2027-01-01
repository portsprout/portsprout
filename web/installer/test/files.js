// Stands in for the window in which a person chooses where a file goes. The file itself is
// one of the browser, in the private folder of the page.
(() => {
  /** `does`: save, cancel, refuse, fill (the disk is full), cut or change (the file). */
  const picker = { does: 'save', used: 0 };
  window.fakePicker = picker;

  window.showSaveFilePicker = async ({ suggestedName }) => {
    if (!navigator.userActivation.isActive) {
      throw new DOMException('Must be handling a user gesture.', 'SecurityError');
    }
    picker.used += 1;
    if (picker.does === 'cancel') {
      throw new DOMException('The user aborted a request.', 'AbortError');
    }
    if (picker.does === 'refuse') throw new DOMException('Not allowed.', 'NotAllowedError');
    const folder = await navigator.storage.getDirectory();
    const handle = await folder.getFileHandle(suggestedName, { create: true });
    const { does } = picker;
    return {
      createWritable: async () => {
        if (does !== 'fill') return handle.createWritable();
        return new WritableStream({
          write() { throw new DOMException('No space left.', 'QuotaExceededError'); },
        });
      },
      getFile: async () => {
        const file = await handle.getFile();
        if (does === 'cut') return new File([file.slice(0, -1)], file.name);
        if (does === 'change') return new File([file.slice(0, -1), 'x'], file.name);
        return file;
      },
    };
  };
})();
