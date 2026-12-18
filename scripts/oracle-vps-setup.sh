#!/usr/bin/env bash
set -euo pipefail

echo "==> Oracle Cloud 1 GB RAM VPS Hazırlık Betiği"

# 1. 2 GB Swap oluşturma (idempotent)
if ! swapon --show | grep -q "/swapfile"; then
  echo "==> 2 GB /swapfile oluşturuluyor..."
  sudo fallocate -l 2G /swapfile || sudo dd if=/dev/zero of=/swapfile bs=1M count=2048
  sudo chmod 600 /swapfile
  sudo mkswap /swapfile
  sudo swapon /swapfile
  if ! grep -q "^/swapfile " /etc/fstab; then
    echo "/swapfile none swap sw 0 0" | sudo tee -a /etc/fstab >/dev/null
  fi
  echo "vm.swappiness=20" | sudo tee /etc/sysctl.d/99-sosyalpulse-swap.conf >/dev/null
  sudo sysctl -p /etc/sysctl.d/99-sosyalpulse-swap.conf >/dev/null || true
else
  echo "==> Swap zaten aktif."
fi

# 2. Docker & Docker Compose kontrolü
if ! command -v docker >/dev/null 2>&1; then
  echo "==> Docker kuruluyor..."
  curl -fsSL https://get.docker.com | sudo sh
  sudo usermod -aG docker "$USER" || true
fi

# 3. Oracle Ubuntu iptables / UFW hatırlatması
echo ""
echo "==> ÖNEMLİ ORACLE VPS AĞ NOTU:"
echo "1. Oracle Cloud Console -> VCN -> Security Lists üzerinden TCP 80, 443 (veya 8080) portlarını açın."
echo "2. Ubuntu imajında yerleşik iptables kuralı varsa açmak için:"
echo "   sudo iptables -I INPUT 6 -m state --state NEW -p tcp --dport 80 -j ACCEPT"
echo "   sudo iptables -I INPUT 6 -m state --state NEW -p tcp --dport 443 -j ACCEPT"
echo "   sudo iptables -I INPUT 6 -m state --state NEW -p tcp --dport 8080 -j ACCEPT"
echo "   sudo netfilter-persistent save"
echo ""
echo "==> Kurulum hazır! Başlatmak için:"
echo "   cp .env.example .env && nano .env"
echo "   docker compose up -d"
