-- Synthetic SQL Server script (SSMS "Generate Scripts" style).
CREATE TABLE [dbo].[Product] (
    [ProductId] INT IDENTITY(1,1) NOT NULL,
    [Sku] NVARCHAR(40) NOT NULL,
    [Description] NVARCHAR(MAX) NULL,
    [Price] MONEY NOT NULL CONSTRAINT [DF_Product_Price] DEFAULT ((0)),
    [Discontinued] BIT NOT NULL DEFAULT ((0)),
    [Added] DATETIME2(7) NOT NULL DEFAULT (sysutcdatetime()),
    [RowGuid] UNIQUEIDENTIFIER NOT NULL DEFAULT (newid()),
    [Version] ROWVERSION NOT NULL,
    CONSTRAINT [PK_Product] PRIMARY KEY CLUSTERED ([ProductId] ASC),
    CONSTRAINT [UQ_Product_Sku] UNIQUE NONCLUSTERED ([Sku] ASC)
)
GO
CREATE TABLE [sales].[OrderLine] (
    [OrderLineId] BIGINT IDENTITY(1000,1) NOT NULL PRIMARY KEY,
    [ProductId] INT NOT NULL,
    [Quantity] SMALLINT NOT NULL CHECK ([Quantity] > 0),
    [Placed] DATETIMEOFFSET NOT NULL DEFAULT (getdate()),
    CONSTRAINT [FK_OrderLine_Product] FOREIGN KEY ([ProductId]) REFERENCES [dbo].[Product] ([ProductId])
)
GO
CREATE NONCLUSTERED INDEX [IX_OrderLine_Product] ON [sales].[OrderLine] ([ProductId] ASC) INCLUDE ([Quantity]) WHERE ([Quantity] > 10)
GO
