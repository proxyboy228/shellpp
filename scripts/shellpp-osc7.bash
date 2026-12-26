# Source in an interactive Bash 5.1+ session. No files are modified.
if [[ $- == *i* ]] && (( BASH_VERSINFO[0] > 5 || (BASH_VERSINFO[0] == 5 && BASH_VERSINFO[1] >= 1) )); then
    __shellpp_osc7() {
        local LC_ALL=C path= byte hex i
        for ((i=0; i<${#PWD}; i++)); do
            byte=${PWD:i:1}
            case $byte in
                [a-zA-Z0-9._~/-]) path+=$byte ;;
                *) printf -v hex '%%%02X' "'$byte"; path+=$hex ;;
            esac
        done
        printf '\033]7;file://%s\033\\' "$path"
    }
    if [[ " ${PROMPT_COMMAND[*]-} " != *" __shellpp_osc7 "* ]]; then
        PROMPT_COMMAND+=(__shellpp_osc7)
    fi
fi
