/* Gives a JAZMIN file that is shared with access keys a new owner key, from C: for when the old one may be known to
 * someone else. Every grant gets a new access key (and an online grant a new unlock token), and the old keys open
 * nothing of the new version.
 *
 *   rotate <file.jzm>          with the owner key in JAZMIN_KEY
 *
 * It prints the new keys: that is the only record of them, so hand each person theirs. The answer says which key
 * each one takes the place of. rust/jazmin-c/README.md says how to build it. */
#include "jazmin.h"

#include <stdio.h>
#include <stdlib.h>

static void check(jazmin_status status, jazmin_error **error) {
    if (status != JAZMIN_OK) {
        fprintf(stderr, "Error %d: %s\n", (int)status, jazmin_error_message(*error));
        jazmin_error_free(*error);
        exit(1);
    }
}

int main(int count, char **arguments) {
    const char *owner = getenv("JAZMIN_KEY");
    jazmin_secrets *made;
    jazmin_buffer answer, secret;
    jazmin_error *error;
    char name[64];
    int n;

    if (count < 2 || owner == NULL) {
        fprintf(stderr, "usage: rotate <file.jzm>, with the owner key in JAZMIN_KEY\n");
        return 2;
    }

    /* The new keys are put in a set of secrets, which starts empty. NULL: a new owner key is made here. */
    check(jazmin_secrets_new(&made, &error), &error);
    check(jazmin_rotate_owner_key(arguments[1], owner, NULL, made, &answer, &error), &error);

    /* The answer has no key in it: for each grant the id of the key it had, its label, and the names of its new key
     * and token in the set. It can be logged. */
    printf("%s\n", (const char *)answer.data);
    jazmin_buffer_free(&answer);

    check(jazmin_secrets_get(made, "ownerKey", &secret, &error), &error);
    printf("Owner key: %s\n", (const char *)secret.data);
    jazmin_buffer_free(&secret);
    /* The grants' keys are "accessKey.0", "accessKey.1" and so on, in the file's order of grants. */
    for (n = 0;; n++) {
        snprintf(name, sizeof name, "accessKey.%d", n);
        if (jazmin_secrets_get(made, name, &secret, NULL) != JAZMIN_OK) {
            break; /* no more grants */
        }
        printf("Access key %d: %s\n", n, (const char *)secret.data);
        jazmin_buffer_free(&secret);
        snprintf(name, sizeof name, "unlockToken.%d", n);
        if (jazmin_secrets_get(made, name, &secret, NULL) == JAZMIN_OK) { /* an online grant */
            printf("Unlock token %d: %s\n", n, (const char *)secret.data);
            jazmin_buffer_free(&secret);
        }
    }
    jazmin_secrets_free(made);
    return 0;
}
