const line = document.getElementById("health");
try {
  const answer = await fetch("/api/health");
  const health = await answer.json();
  line.textContent = answer.ok
    ? `Version ${health.version} is running and its database works.`
    : "The app is running, but its database is not. The log says why.";
} catch {
  line.textContent = "The app is not answering.";
}
