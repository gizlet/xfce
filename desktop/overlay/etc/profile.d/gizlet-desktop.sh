# Interactive convenience only. Desktop tools can use gizlet-admin directly.
if [ "$(id -u)" = 1000 ] && [ -S /run/gizlet/admin.sock ]; then
    alias apt='gizlet-admin apt'
    alias apt-get='gizlet-admin apt-get'
fi
