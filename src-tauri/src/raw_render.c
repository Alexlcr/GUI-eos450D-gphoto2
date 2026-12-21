#include <libraw/libraw.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

typedef struct {
    const unsigned char *data;
    size_t length;
    unsigned int width;
    unsigned int height;
    libraw_processed_image_t *owner;
} CanonRawImage;

/* Each invocation owns a separate LibRaw context. The returned bitmap
   remains allocated until canon_raw_free is called. */
int canon_raw_render(const char *path, CanonRawImage *out, char *error, size_t error_len) {
    libraw_data_t *raw = libraw_init(0);
    if (!raw) {
        if (error_len) snprintf(error, error_len, "LibRaw initialization failed");
        return -1;
    }
    int rc = libraw_open_file(raw, path);
    if (rc == LIBRAW_SUCCESS) rc = libraw_unpack(raw);
    if (rc == LIBRAW_SUCCESS) {
        raw->params.use_camera_wb = 1;
        raw->params.output_color = 1;
        raw->params.output_bps = 8;
        rc = libraw_dcraw_process(raw);
    }
    libraw_processed_image_t *image = NULL;
    if (rc == LIBRAW_SUCCESS) image = libraw_dcraw_make_mem_image(raw, &rc);
    if (rc == LIBRAW_SUCCESS && (!image || image->type != LIBRAW_IMAGE_BITMAP ||
        image->colors != 3 || image->bits != 8 ||
        (size_t)image->width * image->height * 3 != image->data_size)) {
        rc = LIBRAW_DATA_ERROR;
    }
    if (rc != LIBRAW_SUCCESS) {
        if (error_len) snprintf(error, error_len, "%s", libraw_strerror(rc));
        if (image) libraw_dcraw_clear_mem(image);
        libraw_close(raw);
        return rc;
    }
    out->data = image->data;
    out->length = image->data_size;
    out->width = image->width;
    out->height = image->height;
    out->owner = image;
    libraw_close(raw);
    return 0;
}

void canon_raw_free(CanonRawImage *image) {
    if (image->owner) libraw_dcraw_clear_mem(image->owner);
}
