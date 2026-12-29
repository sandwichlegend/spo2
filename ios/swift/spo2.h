// In src/reading.rs.
#include <stdbool.h>
#include <stdint.h>
char *_Nullable spo2_read(const char *_Nonnull server, uint32_t hours, const char *_Nonnull graph);
bool spo2_ask(const char *_Nonnull server, const char *_Nonnull asked);
void spo2_free(char *_Nonnull text);
