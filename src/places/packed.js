// Place: an archive that travels with the program. For tests and tries only.
export const packed = (mark, bytes) => ({ latest: async () => mark, snapshot: async () => new Response(bytes).body });
