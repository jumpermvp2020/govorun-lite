#include <dlfcn.h>
#include <pthread.h>
#include <string.h>
#include "transcribe.h"

#define SYMBOL(name) __typeof__(transcribe_##name) *name

static struct {
    void *library;
    bool ready;
    SYMBOL(open);
    SYMBOL(close);
    SYMBOL(run);
    SYMBOL(full_text);
    SYMBOL(set_abort_callback);
    SYMBOL(model_load_params_init);
    SYMBOL(session_params_init);
    SYMBOL(run_params_init);
} api;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;

static bool prepare(const char *path) {
    pthread_mutex_lock(&lock);
    if (api.library) {
        pthread_mutex_unlock(&lock);
        return api.ready;
    }
    void *library = dlopen(path, RTLD_NOW | RTLD_LOCAL);
    if (!library) goto unavailable;
    SYMBOL(version_commit) = dlsym(library, "transcribe_version_commit");
    const char *commit = version_commit ? version_commit() : NULL;
    if (!commit || strcmp(commit, "d3276db") != 0) goto invalid;
#define LOAD(name) api.name = dlsym(library, "transcribe_" #name); if (!api.name) goto invalid
    LOAD(open);
    LOAD(close);
    LOAD(run);
    LOAD(full_text);
    LOAD(set_abort_callback);
    LOAD(model_load_params_init);
    LOAD(session_params_init);
    LOAD(run_params_init);
#undef LOAD
    SYMBOL(init_backends_default) = dlsym(library, "transcribe_init_backends_default");
    if (!init_backends_default) goto invalid;
    // ggml keeps its backend registrations for the process lifetime.
    api.ready = init_backends_default() == TRANSCRIBE_OK;
    api.library = library;
    pthread_mutex_unlock(&lock);
    return api.ready;
invalid:
    dlclose(library);
unavailable:
    pthread_mutex_unlock(&lock);
    return false;
}

void *govorun_metal_open(const char *library, const char *model) {
    if (!prepare(library)) return NULL;
    struct transcribe_model_load_params model_params;
    api.model_load_params_init(&model_params);
    model_params.backend = TRANSCRIBE_BACKEND_METAL;
    struct transcribe_session_params session_params;
    api.session_params_init(&session_params);
    session_params.n_threads = 4;
    struct transcribe_session *session = NULL;
    if (api.open(model, &model_params, &session_params, &session) == TRANSCRIBE_OK) {
        return session;
    }
    if (session) api.close(session);
    return NULL;
}

void govorun_metal_close(void *session) {
    api.close(session);
}

const char *govorun_metal_decode(void *session, const float *samples, int length,
                                transcribe_abort_callback abort, void *data) {
    struct transcribe_run_params params;
    api.run_params_init(&params);
    params.timestamps = TRANSCRIBE_TIMESTAMPS_NONE;
    api.set_abort_callback(session, abort, data);
    transcribe_status status = api.run(session, samples, length, &params);
    api.set_abort_callback(session, NULL, NULL);
    return status == TRANSCRIBE_OK ? api.full_text(session) : NULL;
}
