ss -ltnp | awk 'NR > 1 { print $4 }' | sort -u
