// In src/reading.rs.
#include <stdint.h>
char *_Nullable spo2_read(const char *_Nonnull server, uint32_t hours);
void spo2_free(char *_Nonnull text);
