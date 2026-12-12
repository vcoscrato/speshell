// A PAM module for the rig's login screen tests: after its password, the account "code" is
// told a code was sent and asked for it, shown as typed; the code is 4242. Other accounts pass
// through.
#include <security/pam_ext.h>
#include <security/pam_modules.h>
#include <stdlib.h>
#include <string.h>

PAM_EXTERN int pam_sm_authenticate(pam_handle_t *pamh, int flags, int argc, const char **argv) {
    const char *user = NULL;
    if (pam_get_user(pamh, &user, NULL) != PAM_SUCCESS || user == NULL || strcmp(user, "code") != 0)
        return PAM_IGNORE;
    pam_info(pamh, "A code was sent to your phone.");
    char *code = NULL;
    if (pam_prompt(pamh, PAM_PROMPT_ECHO_ON, &code, "Code: ") != PAM_SUCCESS || code == NULL)
        return PAM_CONV_ERR;
    int right = strcmp(code, "4242") == 0;
    free(code);
    if (!right) {
        pam_error(pamh, "Wrong code");
        return PAM_AUTH_ERR;
    }
    return PAM_SUCCESS;
}

PAM_EXTERN int pam_sm_setcred(pam_handle_t *pamh, int flags, int argc, const char **argv) {
    return PAM_IGNORE;
}
