// macOS system libcurl ABI. One handle per worker. No Blood slices or
// callbacks survive a call. The protocol, endpoint and retry policy live in Blood.
#include <curl/curl.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

typedef struct {
    CURL *easy;
    CURLM *multi;
    struct curl_slist *headers;
    int attached;
    int paused;
    size_t used;
    unsigned char pending[CURL_MAX_WRITE_SIZE];
} Transfer;

static void wipe(char *p, size_t n) {
    volatile char *v = p;
    while (n--) *v++ = 0;
}

static size_t receive(char *src, size_t size, size_t count, void *context) {
    Transfer *t = context;
    if (size != 1 || count > sizeof(t->pending)) return CURL_WRITEFUNC_ERROR;
    if (t->used) {
        t->paused = 1;
        return CURL_WRITEFUNC_PAUSE;
    }
    memcpy(t->pending, src, count);
    t->used = count;
    return count;
}

void am_https_close(uint64_t handle) {
    Transfer *t = (Transfer *)(uintptr_t)handle;
    if (!t) return;
    if (t->attached) curl_multi_remove_handle(t->multi, t->easy);
    if (t->easy) curl_easy_cleanup(t->easy);
    if (t->multi) curl_multi_cleanup(t->multi);
    for (struct curl_slist *h = t->headers; h; h = h->next)
        wipe(h->data, strlen(h->data));
    curl_slist_free_all(t->headers);
    free(t);
    curl_global_cleanup();
}

static int header(Transfer *t, const char *line) {
    struct curl_slist *list = curl_slist_append(t->headers, line);
    if (!list) return 0;
    t->headers = list;
    return 1;
}

uint64_t am_https_open(const uint8_t *url, size_t url_len, const uint8_t *auth, size_t auth_len,
                       const uint8_t *body, size_t len, int32_t connect_ms, int32_t total_ms, int32_t idle_s) {
    if (!url_len || url_len >= 512 || !auth_len || auth_len >= 8192 || !len ||
        memchr(url, 0, url_len) || memchr(auth, 0, auth_len) ||
        memchr(auth, '\r', auth_len) || memchr(auth, '\n', auth_len)) return 0;
    if (curl_global_init(CURL_GLOBAL_DEFAULT) != CURLE_OK) return 0;
    Transfer *t = calloc(1, sizeof(*t));
    if (!t) { curl_global_cleanup(); return 0; }
    t->easy = curl_easy_init();
    t->multi = curl_multi_init();
    if (!t->easy || !t->multi) goto fail;
    char endpoint[512], line[8192];
    memcpy(endpoint, url, url_len);
    endpoint[url_len] = 0;
    memcpy(line, auth, auth_len);
    line[auth_len] = 0;
    int ok = header(t, line);
    wipe(line, auth_len);
    if (!ok || !header(t, "Content-Type: application/json") ||
        !header(t, "Accept: text/event-stream") || !header(t, "Expect:")) goto fail;

#define SET(option, value) do { if (curl_easy_setopt(t->easy, option, value) != CURLE_OK) goto fail; } while (0)
    SET(CURLOPT_URL, endpoint);
    SET(CURLOPT_PROTOCOLS_STR, "https");
    SET(CURLOPT_PROXY, "");
    SET(CURLOPT_FOLLOWLOCATION, 0L);
    SET(CURLOPT_SSL_VERIFYPEER, 1L);
    SET(CURLOPT_SSL_VERIFYHOST, 2L);
    SET(CURLOPT_NOSIGNAL, 1L);
    SET(CURLOPT_CONNECTTIMEOUT_MS, (long)connect_ms);
    SET(CURLOPT_TIMEOUT_MS, (long)total_ms);
    SET(CURLOPT_LOW_SPEED_LIMIT, 1L);
    SET(CURLOPT_LOW_SPEED_TIME, (long)idle_s);
    SET(CURLOPT_HTTPHEADER, t->headers);
    SET(CURLOPT_POSTFIELDSIZE_LARGE, (curl_off_t)len);
    SET(CURLOPT_COPYPOSTFIELDS, (const char *)body);
    SET(CURLOPT_WRITEFUNCTION, receive);
    SET(CURLOPT_WRITEDATA, t);
#undef SET
    if (curl_multi_add_handle(t->multi, t->easy) != CURLM_OK) goto fail;
    t->attached = 1;
    return (uint64_t)(uintptr_t)t;
fail:
    am_https_close((uint64_t)(uintptr_t)t);
    return 0;
}

// A positive byte count, 0 at EOF, -1 while polling, or a stable failure.
// Return to the caller regularly even when no response bytes have arrived.
int32_t am_https_next(uint64_t handle, uint8_t *out, size_t cap, int32_t *status) {
    Transfer *t = (Transfer *)(uintptr_t)handle;
    if (t->paused) {
        t->paused = 0;
        if (curl_easy_pause(t->easy, CURLPAUSE_CONT) != CURLE_OK) return -2;
    }
    int running = 0;
    if (curl_multi_perform(t->multi, &running) != CURLM_OK) return -2;
    long code = 0;
    curl_easy_getinfo(t->easy, CURLINFO_RESPONSE_CODE, &code);
    *status = (int32_t)code;
    if (t->used) {
        char *type = NULL;
        curl_easy_getinfo(t->easy, CURLINFO_CONTENT_TYPE, &type);
        if (!type || strncasecmp(type, "text/event-stream", 17) ||
            (type[17] && type[17] != ';' && type[17] != ' ')) return -5;
        if (t->used > cap) return -2;
        size_t n = t->used;
        memcpy(out, t->pending, n);
        t->used = 0;
        return (int32_t)n;
    }
    if (running) return curl_multi_poll(t->multi, NULL, 0, 100, NULL) == CURLM_OK ? -1 : -2;
    int left;
    CURLMsg *msg = curl_multi_info_read(t->multi, &left);
    if (!msg || msg->msg != CURLMSG_DONE) return -2;
    switch (msg->data.result) {
        case CURLE_OK: return 0;
        case CURLE_OPERATION_TIMEDOUT: return -3;
        case CURLE_PEER_FAILED_VERIFICATION:
        case CURLE_SSL_CONNECT_ERROR:
        case CURLE_SSL_CACERT_BADFILE: return -4;
        default: return -2;
    }
}
