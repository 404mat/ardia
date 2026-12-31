#define _GNU_SOURCE
#include <dlfcn.h>
#include <lzma.h>

void *g_variant_dict_new(void *from);
void g_variant_dict_insert_value(void *dict, const char *key, void *value);
void *g_variant_dict_end(void *dict);
void *g_variant_new_uint32(uint32_t value);

typedef int generate_delta(void *repo, int optimize, const char *from, const char *to, void *metadata, void *params, void *cancellable, void **error);

int ostree_repo_static_delta_generate(void *repo, int optimize, const char *from, const char *to, void *metadata, void *params, void *cancellable, void **error) {
    generate_delta *generate = (generate_delta *)dlsym(RTLD_NEXT, "ostree_repo_static_delta_generate");
    void *larger_parts = g_variant_dict_new(params);
    g_variant_dict_insert_value(larger_parts, "max-chunk-size", g_variant_new_uint32(300));
    return generate(repo, optimize, from, to, metadata, g_variant_dict_end(larger_parts), cancellable, error);
}

lzma_ret lzma_easy_encoder(lzma_stream *stream, uint32_t preset, lzma_check check) {
    const uint32_t cpus = lzma_cputhreads();
    const lzma_mt options = {
        .threads = cpus == 0 ? 1 : cpus > 16 ? 16 : cpus,
        .block_size = 16 << 20,
        .preset = preset,
        .check = check,
    };
    return lzma_stream_encoder_mt(stream, &options);
}
