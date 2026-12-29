// Offline harness. Fixtures enter on stdin and are never written to the
// CodeRim data directory or passed to MobileRelayClient.
using System.Text.Json;
using CodeRim.Core.Services;

var input = Console.In.ReadToEnd();
var web = new JsonSerializerOptions(JsonSerializerDefaults.Web);
T Read<T>() => JsonSerializer.Deserialize<T>(input, web) ?? throw new InvalidDataException();
void Write<T>(T value) => Console.Write(JsonSerializer.Serialize(value, web));
switch (args[0])
{
    case "snapshot":
    case "shared":
        var source = JsonSerializer.Deserialize<CompanionSnapshot>(input, CompanionFile.JsonOptions)
            ?? throw new InvalidDataException();
        var now = DateTimeOffset.FromUnixTimeSeconds(1768478400);
        var session = new SessionActivity("fixture", "codex", "Synthetic task", "busy", now.AddSeconds(-20));
        Write(MobileSnapshotBuilder.Create(source, [session], args[0] == "shared", now));
        break;
    case "label": Write(new MobileDesktopLabel("windows", "Fixture")); break;
    case "offer": Write(MobilePairingLink.Create(new Uri("https://relay.test"), Read<MobilePairingStart>())); break;
    case "poll": Write(Read<MobilePairingPoll>()); break;
    case "reply":
        var ack = Read<MobileSnapshotReply>();
        if (!ack.Ok || ack.Interval != 300) throw new InvalidDataException();
        Write(true);
        break;
    default: throw new InvalidDataException();
}
