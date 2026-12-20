# Generates the 300-row heavy page used by the WS04 cache self-test.
# Self-contained: no WS03 `For`/`items` binding is referenced.
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path | Join-Path -ChildPath '..\examples\pages'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine('<Page id="heavy-cache" title="重页面 · 缓存自测" cache="true">')
[void]$sb.AppendLine('  <Column spacing="2">')
for ($i = 1; $i -le 300; $i++) {
    $id = 'R{0:D3}' -f $i
    $title = "负载均衡任务条目 $i 号记录"
    $status = if ($i % 3 -eq 0) { '失败' } elseif ($i % 3 -eq 1) { '运行中' } else { '待命' }
    $value = '{0:F1}' -f (($i * 7.3) % 100)
    [void]$sb.AppendLine('    <Row height="32">')
    [void]$sb.AppendLine("      <Text width=`"90`" class=`"tag`">$id</Text>")
    [void]$sb.AppendLine("      <Text width=`"360`" font_size=`"12`">$title</Text>")
    [void]$sb.AppendLine("      <Chip background=`"accent`">$status</Chip>")
    [void]$sb.AppendLine("      <Text width=`"90`" class=`"tag`">$value</Text>")
    [void]$sb.AppendLine('    </Row>')
}
[void]$sb.AppendLine('  </Column>')
[void]$sb.AppendLine('</Page>')
$path = Join-Path $dir 'heavy_cache.xml'
Set-Content -Path $path -Value $sb.ToString() -Encoding UTF8
Write-Output ("wrote {0} bytes, rows={1}" -f (Get-Item $path).Length, 300)
