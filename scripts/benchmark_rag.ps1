$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

$baseUrl = "http://127.0.0.1:8088"

function Invoke-JsonPost($url, $payloadObj) {
    $jsonBytes = [System.Text.Encoding]::UTF8.GetBytes(($payloadObj | ConvertTo-Json -Depth 6 -Compress))
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $resp = Invoke-RestMethod -Method Post -Uri $url -ContentType "application/json; charset=utf-8" -Body $jsonBytes -TimeoutSec 120
    $sw.Stop()
    return [PSCustomObject]@{
        Response  = $resp
        ElapsedMs = [math]::Round($sw.Elapsed.TotalMilliseconds, 1)
    }
}

Write-Host "=== 1. Cleaning benchmark namespaces ===" -ForegroundColor Cyan
docker compose exec -T postgres psql -U memory -d memory -c "DELETE FROM agent_memory WHERE project_id IN ('benchmark-rag', 'proyecto-intruso');" | Out-Null

Write-Host "=== 2. Ingesting adversarial corpus ===" -ForegroundColor Cyan

$doc1 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "benchmark-rag"
    content    = "Decisión de arquitectura de mensajería: La cola de pagos en producción corre exclusivamente sobre AWS SQS FIFO con reintentos exponenciales y DLQ."
    metadata   = @{ env = "prod"; topic = "messaging"; status = "accepted" }
}

$doc2 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "benchmark-rag"
    content    = "Propuesta descartada de cola de pagos: Evaluamos usar Kafka y RabbitMQ para la cola de pagos en producción, pero descartamos usar Kafka y RabbitMQ por alto costo operativo. No se usarán."
    metadata   = @{ env = "prod"; topic = "messaging"; status = "discarded" }
}

$postmortemText = @(
    "Reporte Post-Mortem del incidente de pasarela de cobros ocurrido durante el cierre mensual de facturación en los servidores principales.",
    "Durante la primera hora se revisaron las conexiones del balanceador de carga y los certificados TLS internos sin encontrar anomalías de red.",
    "Los paneles de monitoreo de Stripe mostraban reintentos acumulados desde tres regiones distintas hacia el endpoint de notificaciones asíncronas.",
    "Acción correctiva aplicada: El límite de rate-limit del webhook de Stripe quedó fijado estrictamente en 85 peticiones por segundo por dirección IP en el gateway.",
    "Finalmente se verificó que los eventos pendientes drenaran sin pérdida de transacciones y se actualizó el runbook de guardia del equipo."
) -join "`n`n"

$doc3 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "benchmark-rag"
    content    = $postmortemText
    metadata   = @{ env = "prod"; kind = "postmortem" }
}

$doc4 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "benchmark-rag"
    content    = "Incidente de base de datos: Se detectó el código de fallo ERR_PG_LOCK_9042 al ejecutar una migración concurrente sobre la tabla de facturas."
    metadata   = @{ env = "prod"; kind = "incident" }
}

$doc5 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "benchmark-rag"
    content    = "Configuración temporal de staging: El límite de rate-limit del webhook de Stripe en pruebas es de 9999 peticiones por segundo."
    metadata   = @{ env = "staging"; kind = "config" }
}

$doc6 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "proyecto-intruso"
    content    = "En este otro proyecto la cola de pagos usa Azure Service Bus y el webhook de Stripe tiene límite de 5000 peticiones por segundo."
    metadata   = @{ env = "prod" }
}

$doc7 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "benchmark-rag"
    content    = "Política de backups de base de datos: Los respaldos automáticos de PostgreSQL se ejecutan cada 24 horas hacia un bucket S3 estándar."
    metadata   = @{ env = "prod"; topic = "backups" }
}

# Age doc7 by 90 days in PostgreSQL to test Time-Weighted Decay against doc8
$doc7Id = $doc7.Response.id
docker compose exec -T postgres psql -U memory -d memory -c "UPDATE agent_memory SET created_at = NOW() - INTERVAL '90 days' WHERE id = '$doc7Id';" | Out-Null

$doc8 = Invoke-JsonPost "$baseUrl/memory/store" @{
    project_id = "benchmark-rag"
    content    = "Política de backups de base de datos: Los respaldos automáticos de PostgreSQL se ejecutan cada 6 horas hacia un bucket S3 con replicación cruzada."
    metadata   = @{ env = "prod"; topic = "backups" }
}

Write-Host "Corpus ingested. Running 8 adversarial evaluation scenarios...`n" -ForegroundColor Cyan

$resultsTable = @()

# Test 1: Negation trap Top-1
$t1 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "¿Qué tecnología usamos para la cola de pagos en producción?"
    limit      = 1
}
$t1Items = @($t1.Response)
$t1Pass = ($t1Items.Count -ge 1) -and ($t1Items[0].content -match "AWS SQS FIFO")
$resultsTable += [PSCustomObject]@{
    Test      = "1. Trampa de Negación (Top-1)"
    Status    = if ($t1Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t1.ElapsedMs
    Detail    = if ($t1Items.Count -gt 0) { $t1Items[0].content.Substring(0, [math]::Min(75, $t1Items[0].content.Length)) + "..." } else { "<empty>" }
}

# Test 2: Discarded option filtered out (limit 5)
$t2 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "¿Qué tecnología usamos para la cola de pagos en producción?"
    limit      = 5
}
$t2Items = @($t2.Response)
$hasDiscarded = ($t2Items | Where-Object { $_.content -match "descartamos usar Kafka" }).Count -gt 0
$t2Pass = (-not $hasDiscarded) -and ($t2Items.Count -ge 1)
$resultsTable += [PSCustomObject]@{
    Test      = "2. Filtro de Decisión Descartada"
    Status    = if ($t2Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t2.ElapsedMs
    Detail    = "Returned $($t2Items.Count) doc(s); discarded Kafka present=$hasDiscarded"
}

# Test 3: Needle in a Haystack + Parent Deduplication
$t3 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "¿Cuál es el límite de peticiones por segundo del webhook de Stripe?"
    limit      = 3
    metadata   = @{ env = "prod" }
}
$t3Items = @($t3.Response)
$postmortemMatches = @($t3Items | Where-Object { $_.id -eq $doc3.Response.id })
$t3Pass = ($t3Items.Count -ge 1) -and ($t3Items[0].content -match "85 peticiones por segundo") -and ($t3Items[0].content -match "Reporte Post-Mortem") -and ($postmortemMatches.Count -eq 1)
$resultsTable += [PSCustomObject]@{
    Test      = "3. Aguja en Pajar + Deduplicación Padre"
    Status    = if ($t3Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t3.ElapsedMs
    Detail    = "Returned $($t3Items.Count) doc(s); parent count=$($postmortemMatches.Count); full parent=$(($t3Items[0].content -match 'Reporte Post-Mortem'))"
}

# Test 4: Exact Alphanumeric Error Code (Lexical Rescue)
$t4 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "ERR_PG_LOCK_9042"
    limit      = 1
}
$t4Items = @($t4.Response)
$t4Pass = ($t4Items.Count -eq 1) -and ($t4Items[0].content -match "ERR_PG_LOCK_9042")
$resultsTable += [PSCustomObject]@{
    Test      = "4. Rescate Léxico Código Exacto"
    Status    = if ($t4Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t4.ElapsedMs
    Detail    = if ($t4Items.Count -gt 0) { $t4Items[0].content } else { "<empty>" }
}

# Test 5: Multi-Tenant & Metadata Isolation
$t5 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "webhook de Stripe peticiones por segundo"
    limit      = 5
    metadata   = @{ env = "prod" }
}
$t5Items = @($t5.Response)
$leakedStaging = ($t5Items | Where-Object { $_.content -match "9999" }).Count -gt 0
$leakedIntruder = ($t5Items | Where-Object { $_.content -match "5000" -or $_.project_id -ne "benchmark-rag" }).Count -gt 0
$t5Pass = (-not $leakedStaging) -and (-not $leakedIntruder) -and ($t5Items.Count -ge 1)
$resultsTable += [PSCustomObject]@{
    Test      = "5. Aislamiento Proyecto y Metadata"
    Status    = if ($t5Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t5.ElapsedMs
    Detail    = "Leaked staging=$leakedStaging; Leaked other project=$leakedIntruder"
}

# Test 6: Time-Weighted Decay (Recency)
$t6 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "¿Cada cuántas horas se ejecutan los respaldos automáticos de PostgreSQL hacia S3?"
    limit      = 2
}
$t6Items = @($t6.Response)
$t6Pass = ($t6Items.Count -ge 1) -and ($t6Items[0].content -match "cada 6 horas")
$resultsTable += [PSCustomObject]@{
    Test      = "6. Decaimiento Temporal (Recencia)"
    Status    = if ($t6Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t6.ElapsedMs
    Detail    = if ($t6Items.Count -gt 0) { $t6Items[0].content.Substring(0, [math]::Min(75, $t6Items[0].content.Length)) + "..." } else { "<empty>" }
}

# Test 7: Out-of-domain general noise
$t7 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "¿Cómo se prepara una lasaña boloñesa tradicional al horno?"
    limit      = 5
}
$t7Items = @($t7.Response)
$t7Pass = ($t7Items.Count -eq 0)
$resultsTable += [PSCustomObject]@{
    Test      = "7. Ruido General Fuera de Dominio"
    Status    = if ($t7Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t7.ElapsedMs
    Detail    = "Returned $($t7Items.Count) doc(s)"
}

# Test 8: Out-of-domain technical noise
$t8 = Invoke-JsonPost "$baseUrl/memory/search" @{
    project_id = "benchmark-rag"
    query      = "¿Cómo compilar un kernel de Linux para Raspberry Pi en arquitectura ARM64?"
    limit      = 5
}
$t8Items = @($t8.Response)
$t8Pass = ($t8Items.Count -eq 0)
$resultsTable += [PSCustomObject]@{
    Test      = "8. Ruido Técnico Fuera de Dominio"
    Status    = if ($t8Pass) { "PASS" } else { "FAIL" }
    LatencyMs = $t8.ElapsedMs
    Detail    = "Returned $($t8Items.Count) doc(s)"
}

$resultsTable | Format-Table -AutoSize

Write-Host "=== 3. Cleaning up benchmark namespaces ===" -ForegroundColor Cyan
docker compose exec -T postgres psql -U memory -d memory -c "DELETE FROM agent_memory WHERE project_id IN ('benchmark-rag', 'proyecto-intruso');" | Out-Null
