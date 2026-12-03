#include <stdio.h>
#include <string.h>

static void reverse(char *s)
{
    size_t i = 0, j = strlen(s);
    while (j > i + 1) {
        char t = s[i];
        s[i++] = s[--j];
        s[j] = t;
    }
}

int main(void)
{
    char word[] = "paste";
    reverse(word);
    printf("%s\n", word);
    return 0;
}
