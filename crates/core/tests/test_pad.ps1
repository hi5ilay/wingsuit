# A harmless window for the desktop test to operate.
Add-Type -AssemblyName System.Windows.Forms
$form = New-Object Windows.Forms.Form -Property @{ Text = 'Wingsuit Test Pad'; Width = 420; Height = 300; StartPosition = 'CenterScreen' }
$note = New-Object Windows.Forms.TextBox -Property @{ AccessibleName = 'Note'; Left = 20; Top = 20; Width = 340 }
$secret = New-Object Windows.Forms.TextBox -Property @{ AccessibleName = 'Secret'; Left = 20; Top = 60; Width = 340; UseSystemPasswordChar = $true; Text = 'do-not-read-me' }
$result = New-Object Windows.Forms.Label -Property @{ Text = 'Nothing yet'; Left = 20; Top = 100; Width = 340 }
$copy = New-Object Windows.Forms.Button -Property @{ Text = 'Copy down'; Left = 20; Top = 140; Width = 120 }
$delete = New-Object Windows.Forms.Button -Property @{ Text = 'Delete all'; Left = 160; Top = 140; Width = 120 }
$copy.Add_Click({ $result.Text = "Got: $($note.Text)" })
$delete.Add_Click({ $result.Text = 'Deleted' })
$form.Controls.AddRange(@($note, $secret, $result, $copy, $delete))
# Never outlive a failed test.
$timer = New-Object Windows.Forms.Timer -Property @{ Interval = 45000; Enabled = $true }
$timer.Add_Tick({ $form.Close() })
[void]$form.ShowDialog()
