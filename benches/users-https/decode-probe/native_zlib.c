/* Diagnostic native gzip decode probe; not production code or a replacement for multi-member handling. */
#include <zlib.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
static unsigned char *read_file(const char *path, size_t *size) {
    FILE *f = fopen(path, "rb"); if (!f) exit(1);
    fseek(f, 0, SEEK_END); *size = (size_t)ftell(f); rewind(f);
    unsigned char *p = malloc(*size); if (!p || fread(p, 1, *size, f) != *size) exit(2);
    fclose(f); return p;
}
static double now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec + t.tv_nsec * 1e-9; }
int main(int argc, char **argv) {
    if (argc != 3) return 1;
    size_t input_size, expected_size;
    unsigned char *input = read_file(argv[1], &input_size), *expected = read_file(argv[2], &expected_size);
    printf("zlib=%s\n", zlibVersion());
    for (int round = 1; round <= 3; round++) {
        double start = now();
        for (int n = 0; n < 10000; n++) {
            unsigned char *output = malloc(expected_size + 1); if (!output) return 2;
            z_stream stream = {0};
            stream.next_in = input; stream.avail_in = (uInt)input_size;
            stream.next_out = output; stream.avail_out = (uInt)expected_size + 1;
            if (inflateInit2(&stream, 31) != Z_OK) return 3;
            int status = inflate(&stream, Z_FINISH);
            if (status != Z_STREAM_END || stream.avail_in || stream.total_out != expected_size || memcmp(output, expected, expected_size)) return 4;
            if (inflateEnd(&stream) != Z_OK) return 5;
            free(output);
        }
        printf("round=%d,us=%.3f\n", round, (now() - start) * 1e6 / 10000);
    }
    free(input); free(expected); return 0;
}
