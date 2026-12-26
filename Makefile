.PHONY: cluster-up cluster-build cluster-down cluster-status

cluster-up:
	chmod +x scripts/docker-run-cluster.sh
	./scripts/docker-run-cluster.sh

cluster-build:
	chmod +x scripts/docker-run-cluster.sh
	./scripts/docker-run-cluster.sh --build

cluster-down:
	chmod +x scripts/docker-stop-cluster.sh
	./scripts/docker-stop-cluster.sh

cluster-status:
	docker ps --filter "name=payment-rust-" --format "table {{.Names}}\t{{.Status}}\t{{.Ports}}"
