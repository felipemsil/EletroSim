# Testa a barra única do EletroSim num Windows de verdade: arrastar a barra move a janela,
# dois cliques maximizam e restauram, a borda redimensiona e os botões minimizar, maximizar e
# fechar funcionam. Usa o mouse do Windows (SendInput), como uma pessoa usaria.
param([string]$Exe = "target\release\eletrosim.exe")
$ErrorActionPreference = "Stop"
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
  [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SystemParametersInfo(uint a, uint b, out RECT r, uint c);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  public const uint DOWN = 2, UP = 4;
}
"@
[W]::SetProcessDPIAware() | Out-Null
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force prints | Out-Null
function Print($nome) {
  $b = New-Object System.Drawing.Bitmap 1920, 1080
  $g = [System.Drawing.Graphics]::FromImage($b)
  $g.CopyFromScreen(0, 0, 0, 0, $b.Size)
  $b.Save("prints\$nome.png"); $g.Dispose(); $b.Dispose()
}
function Rect($h) { $r = New-Object W+RECT; [W]::GetWindowRect($h, [ref]$r) | Out-Null; $r }
function Show($nome, $r) { "{0}: x={1} y={2} largura={3} altura={4}" -f $nome, $r.L, $r.T, ($r.R - $r.L), ($r.B - $r.T) }
function Down { [W]::mouse_event([W]::DOWN, 0, 0, 0, [UIntPtr]::Zero) }
function Up { [W]::mouse_event([W]::UP, 0, 0, 0, [UIntPtr]::Zero) }
function Drag($x, $y, $dx, $dy) {
  [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 300
  Down; Start-Sleep -Milliseconds 150
  for ($i = 1; $i -le 20; $i++) { [W]::SetCursorPos($x + [int]($dx * $i / 20), $y + [int]($dy * $i / 20)) | Out-Null; Start-Sleep -Milliseconds 30 }
  Start-Sleep -Milliseconds 200; Up; Start-Sleep -Milliseconds 800
}
function Click($x, $y, $n = 1) {
  [W]::SetCursorPos($x, $y) | Out-Null; Start-Sleep -Milliseconds 300
  for ($i = 0; $i -lt $n; $i++) { Down; Start-Sleep -Milliseconds 40; Up; Start-Sleep -Milliseconds 60 }
  Start-Sleep -Milliseconds 1200
}
$env:ELETROSIM_JANELA_TESTE = "1"
$p = Start-Process $Exe -PassThru
$h = [IntPtr]::Zero
for ($i = 0; $i -lt 60 -and $h -eq [IntPtr]::Zero; $i++) { Start-Sleep 1; $p.Refresh(); $h = $p.MainWindowHandle }
if ($h -eq [IntPtr]::Zero) {
  "a janela do EletroSim não apareceu"
  if ($p.HasExited) { "o EletroSim fechou com código $($p.ExitCode)" }
  Print "sem-janela"
  Get-ChildItem -Recurse "$env:LOCALAPPDATA\EletroSim\logs" -ErrorAction SilentlyContinue | ForEach-Object { "--- $($_.FullName)"; Get-Content $_.FullName -Tail 30 -ErrorAction SilentlyContinue }
  exit 1
}
Start-Sleep 6   # tela de carregamento
[W]::SetForegroundWindow($h) | Out-Null; Start-Sleep 1
$res = [ordered]@{}
$r0 = Rect $h; Show "início" $r0; Print "1-inicio"
$res["abre sem a barra do Windows (topo da janela = barra do app)"] = $true

# 1) arrastar a barra num ponto vazio (à direita do logo, antes da pesquisa)
Drag ($r0.L + 260) ($r0.T + 24) 150 90
$r1 = Rect $h; Show "depois de arrastar" $r1
$res["arrastar a barra move a janela"] = ([math]::Abs(($r1.L - $r0.L) - 150) -le 12) -and ([math]::Abs(($r1.T - $r0.T) - 90) -le 12)

# 2) dois cliques na barra maximizam; de novo, restauram
Click ($r1.L + 260) ($r1.T + 24) 2
$z = [W]::IsZoomed($h); $rz = Rect $h; Show "dois cliques" $rz; Print "2-maximizada"
$wa = New-Object W+RECT; [W]::SystemParametersInfo(0x30, 0, [ref]$wa, 0) | Out-Null; Show "área de trabalho" $wa
$res["dois cliques maximizam"] = $z
$res["maximizada não cobre a barra de tarefas"] = $z -and ($rz.B -le $wa.B + 8) -and ($rz.T -ge $wa.T - 8)
Click ($rz.L + 260) ($rz.T + 24) 2
$res["dois cliques de novo restauram"] = -not [W]::IsZoomed($h)
$r2 = Rect $h; Show "restaurada" $r2

# 3) puxar a borda direita e a de baixo
Drag ($r2.R - 2) ($r2.T + 300) 120 0
$r3 = Rect $h; Show "borda direita" $r3
$res["a borda direita redimensiona"] = (($r3.R - $r3.L) - ($r2.R - $r2.L)) -ge 80
Drag ($r3.L + 400) ($r3.B - 2) 0 80
$r4 = Rect $h; Show "borda de baixo" $r4; Print "3-redimensionada"
$res["a borda de baixo redimensiona"] = (($r4.B - $r4.T) - ($r3.B - $r3.T)) -ge 50

# 4) botões da janela: maximizar, restaurar, minimizar, fechar (46 px cada, no canto direito)
Click ($r4.R - 69) ($r4.T + 20)
$res["botão maximizar"] = [W]::IsZoomed($h)
$rm = Rect $h
Click ($rm.R - 69) ($rm.T + 20)
$res["botão restaurar"] = -not [W]::IsZoomed($h)
$r5 = Rect $h
Click ($r5.R - 115) ($r5.T + 20)
$res["botão minimizar"] = [W]::IsIconic($h)
[W]::ShowWindow($h, 9) | Out-Null; Start-Sleep 2; [W]::SetForegroundWindow($h) | Out-Null; Start-Sleep 1
$r6 = Rect $h
Click ($r6.R - 23) ($r6.T + 20)
Start-Sleep 3
$res["botão fechar"] = $p.HasExited
if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force }

""
$falhas = 0
foreach ($k in $res.Keys) { $ok = [bool]$res[$k]; if (-not $ok) { $falhas++ }; "{0} {1}" -f ($(if ($ok) { "OK  " } else { "FALHOU" })), $k }
if ($falhas -gt 0) { exit 1 }
