#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum { SPO2_SYSTEM = 0, SPO2_GENEVA = 1, SPO2_LUCIDA_GRANDE = 2 };

double spo2_text_width(const char *text, double size, int bold, int face);
void spo2_text_draw(uint8_t *alpha, int width, int height, double scale, double x, double baseline,
                    const char *text, double size, int bold, int face, double opacity);
// Writes the time of day at `unix_secs` as the user's settings show it, such as "21:41" or "9:41 PM".
void spo2_short_time(double unix_secs, char *out, size_t size);
void spo2_on_outside_click(void (*clicked)(void));
// Fills left, right, bottom of the status item, then left, right, bottom of its screen's usable area,
// in points from the top left of the first screen. Main thread only.
bool spo2_status_item_place(double place[5]);
// These two draw into zeroed RGBA. A symbol of `size` points goes in the middle, in black.
void spo2_symbol_draw(uint8_t *rgba, int width, int height, double scale, const char *name, double size);
// Draws the picture in a file. False when there is none.
bool spo2_picture_draw(const char *path, uint8_t *rgba, int side);
void spo2_file_icon(const char *path, uint8_t *rgba, int side);
// A process's icon is that of the app it is part of. False when the process has gone.
bool spo2_process_icon(int32_t pid, bool app_only, uint8_t *rgba, int side);
// Whether the app's window has square corners, now and whenever it opens. Main thread only.
void spo2_square_window(bool square);
void spo2_dark_popover(bool dark);
bool spo2_has_battery(void);
// The chip's name, such as "Apple M6".
void spo2_chip(char *out, size_t size);
// Seconds to add to `unix_secs` for the time on the wall, and an hour or a day as an axis names it.
double spo2_utc_offset(double unix_secs);
void spo2_tick_name(double unix_secs, bool day, char *out, size_t size);
