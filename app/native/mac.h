#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum { SPO2_SYSTEM = 0, SPO2_OPENMONO = 1, SPO2_GENEVA = 2 };

// The bytes must outlive the process.
void spo2_font_add(const uint8_t *bytes, size_t count);
double spo2_text_width(const char *text, double size, int bold, int face);
void spo2_text_draw(uint8_t *alpha, int width, int height, double scale, double x, double baseline,
                    const char *text, double size, int bold, int face, double opacity);
void spo2_on_outside_click(void (*clicked)(void));
// Fills left, right, bottom of the status item, then left, right, bottom of its screen's usable area,
// in points from the top left of the first screen. Main thread only.
bool spo2_status_item_place(double place[6]);
