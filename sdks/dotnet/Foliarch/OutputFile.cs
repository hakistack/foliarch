namespace Foliarch;

internal static class OutputFile
{
    /// <summary>
    /// Writes a file next to its place first, so that nobody sees half of it and an old one stays
    /// whole if this fails. A symbolic link stays one, and on Unix the file keeps its permissions.
    /// </summary>
    internal static void Write(string path, byte[] content)
    {
        var old = new FileInfo(path);
        if (old.LinkTarget is not null && old.ResolveLinkTarget(returnFinalTarget: true) is FileInfo target)
        {
            old = target;
        }
        var temporary = Path.Combine(old.DirectoryName!, $".{Guid.NewGuid():N}.tmp");
        try
        {
            File.WriteAllBytes(temporary, content);
            if (old.Exists && !OperatingSystem.IsWindows())
            {
                File.SetUnixFileMode(temporary, old.UnixFileMode);
            }
            File.Move(temporary, old.FullName, overwrite: true);
        }
        catch
        {
            File.Delete(temporary);
            throw;
        }
    }
}
